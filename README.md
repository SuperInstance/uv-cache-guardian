# uv-cache-guardian 🛡️

**Resource-aware caching for `uv` package management.**

[![CI](https://github.com/SuperInstance/uv-cache-guardian/actions/workflows/ci.yml/badge.svg)](https://github.com/SuperInstance/uv-cache-guardian/actions/workflows/ci.yml)
[![Crates.io](https://img.shields.io/crates/v/uv-cache-guardian.svg)](https://crates.io/crates/uv-cache-guardian)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

**uv is fast.** This tells you when its cache outgrows your disk budget.

---

## The Problem

You use [`uv`](https://github.com/astral-sh/uv) — the fastest Python package manager (85K stars, orders of magnitude faster than pip). It downloads everything, caches everything, and never asks if you actually _need_ everything.

The result? Your CI bills are insane because:
- The cache grows unchecked (disk budget blown)
- Every PR downloads the same packages (bandwidth budget blown)
- Pipeline runs creep past 5 minutes (time budget blown)
- You've got 47 projects and they're all caching independent copies of `numpy`

## The Solution

`uv-cache-guardian` thinks in **three conservation laws**. The command line measures one of them, disk. It removes nothing.

| Law | Default Budget | What it does |
|-----|---------------|----------------------------|
| 💾 **Disk** | 5 GB | Measured. `check` exits with an error when over |
| 🌐 **Bandwidth** | - | Not measured. `analyze` lists repeated downloads in a history you supply |
| ⏱ **Time** | - | Not measured |

## Quick Start

### Install

```bash
# From crates.io
cargo install uv-cache-guardian

# Or build from source
git clone https://github.com/SuperInstance/uv-cache-guardian.git
cd uv-cache-guardian
cargo build --release
./target/release/uv-cache-guardian --help
```

### Basic Usage

```bash
# Check current cache status
uv-cache-guardian status

# Output JSON for CI
uv-cache-guardian status --format json

# Check with a custom disk budget
uv-cache-guardian check --max-disk 10GB

# Generate a snapshot
uv-cache-guardian snapshot --output cache-state.json

# Analyze project dependency profiles
uv-cache-guardian check --projects requirements.txt uv.lock

# CI optimization from history
uv-cache-guardian analyze --history ci-downloads.csv
```

## Conservation Laws

### 💾 Disk Conservation

The disk budget caps uv's cache folder size. A folder that is missing or cannot be read is an error, not an empty cache.

```bash
# List packages that only one of your projects uses
uv-cache-guardian evict --projects app/uv.lock tool/requirements.txt
```

Package sizes are not measured, so there is no size target. `uv.lock` and requirements files are read; `-r` includes are not followed.

### 🌐 Bandwidth Conservation

Downloads are not tracked. `analyze` reads a history you write yourself and lists packages that several PRs downloaded.

```bash
uv-cache-guardian analyze --history ci-logs.csv
```

### ⏱ Time Conservation

The command line does not time anything. The library has `ConservationChecker::check_time` for a duration you measured.

## Phase Detection

`uv-cache-guardian` uses a phase model inspired by **crackle-runtime** to adapt its behavior:

| Phase | Emoji | Condition | Action |
|-------|-------|-----------|--------|
| **Stable** | ✅ | < 70% disk utilization | No action needed |
| **PreTransition** | ⚠️ | 70–90% utilization, growing (library only: the command does not measure growth) | Proactive pruning recommended |
| **Transitioning** | 🔥 | > 90% utilization | Aggressive eviction needed |
| **PostTransition** | 🔄 | Cache recently pruned | Monitor recovery |

```text
$ uv-cache-guardian status
📦 Cache: 3.42 GB / 5.00 GB
Phase: ✅ Stable
Action: No action needed (growth is not measured)

💾 ✓ Disk Conservation — 68.4% used (3672000000.0 / 5368709120.0)
🌐 Bandwidth: not measured
⏱ Time: not measured
```

## Intelligent Eviction with KL Divergence

The eviction strategy is the crown jewel. It ranks projects by how little their dependencies overlap with the others.

### How it works

1. Each project gets a **dependency profile** — an even spread over its package names
2. The **Jensen-Shannon divergence** between profiles measures how different two projects are
3. Projects least like the rest are ranked first
4. A package that another project also uses is never listed for eviction

The `EvictionStrategy` provides:
- **KL divergence** — asymmetric, sensitive to missing packages
- **Smoothed KL divergence** — handles zero probabilities gracefully
- **Jensen-Shannon divergence** — symmetric, at most ln 2
- **Similarity metric** — 1/(1+JS)
- **Eviction scoring** — dissimilarity times cache size in MB, when you supply sizes

## CI Optimization

When analyzing CI history, the guardian identifies packages downloaded by multiple PRs within a time window:

```bash
$ uv-cache-guardian analyze --history ci.csv
📊 CI Optimization Report
========================
Records analyzed: 3
Total downloads: 13

Top packages:
  numpy — downloaded 3 times
  pandas — downloaded 1 times
  flask — downloaded 1 times

Overlapping packages (same pkg, multiple PRs):
  numpy

Cache warming suggestions:
  🔥 Pre-warm numpy in CI cache — 3 PR(s) downloaded it
```

Create a CSV with columns `pr_id,packages,total_bytes,duration_seconds` (a header row is optional):

```text
PR-1234,"numpy,pandas,python-dateutil,pytz",45000000,45
PR-1235,"numpy,scipy,scikit-learn,joblib",85000000,90
PR-1236,"flask,requests,jinja2,werkzeug,numpy",30000000,35
```

## Serde Snapshots

`snapshot` (or `status --format json`) writes a JSON snapshot for CI audit trails: cache stats, the disk result and the phase.

```bash
# Capture a snapshot
uv-cache-guardian snapshot --output audit-2026-06-01.json

# Read it back programmatically
```

```rust,no_run
use uv_cache_guardian::snapshot::CacheSnapshot;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let snapshot = CacheSnapshot::from_json_file("audit-2026-06-01.json")?;
    println!("{}", snapshot.summary_line());
    // ✅ [2026-06-01 12:00:00 UTC] Cache: 3.42 GB - 1 conservation check(s), phase: Stable (No action needed), 0 project(s)
    Ok(())
}
```

## Library Usage

Add to your `Cargo.toml`:

```toml
[dependencies]
uv-cache-guardian = "0.2"
```

### Programmatic API

```rust,no_run
use uv_cache_guardian::monitor::CacheGuardian;
use uv_cache_guardian::conservation::ConservationChecker;
use uv_cache_guardian::phase::PhaseDetector;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Monitor cache
    // Give a real path: the library does not expand `~`.
    let guardian = CacheGuardian::new("/home/me/.cache/uv");
    let stats = guardian.measure()?;
    println!("Cache size: {}", CacheGuardian::format_bytes(stats.cache_size_bytes));

    // Check conservation
    let results = ConservationChecker::check_all(
        stats.cache_size_bytes, 5_000_000_000,  // disk
        0, 10_000_000_000,                      // bandwidth
        0, 300,                                  // time
    );
    for r in &results {
        println!("{}", r.message);
    }

    // Detect phase
    let detector = PhaseDetector::default();
    let disk_util = stats.cache_size_bytes as f64 / 5_000_000_000.0;
    let phase = detector.detect(disk_util);
    println!("Phase: {} {}", phase.emoji(), phase.label());

    Ok(())
}
```

### Dependency Profiling & Eviction

```rust
use uv_cache_guardian::eviction::{
    DependencyProfile, EvictionStrategy, ProjectProfile,
};

let proj_a = ProjectProfile::new(
    "data-science",
    DependencyProfile::from_counts(
        vec![("numpy".to_string(), 3), ("pandas".to_string(), 2)],
    ),
    50_000_000,
);

let proj_b = ProjectProfile::new(
    "web-app",
    DependencyProfile::from_counts(
        vec![("flask".to_string(), 2), ("requests".to_string(), 1)],
    ),
    20_000_000,
);

// Find which project to evict first
let ranked = EvictionStrategy::rank_eviction_candidates(&[proj_a, proj_b]);
for (project, score) in &ranked {
    println!("{} — eviction score: {:.4}", project.name, score);
}
```

## Architecture

```text
uv-cache-guardian/
├── src/
│   ├── main.rs          — CLI entrypoint
│   ├── lib.rs           — Re-exports
│   ├── monitor.rs       — CacheGuardian, CacheStats, budgets
│   ├── conservation.rs  — Conservation law checking
│   ├── phase.rs         — Phase detection (crackle-runtime model)
│   ├── eviction.rs      — KL divergence eviction strategy
│   ├── snapshot.rs      — Serde snapshots for CI audit
│   ├── ci.rs            — CI optimization & cache warming
│   ├── cli.rs           — Clap CLI definition
│   └── examples/
│       ├── basic_monitoring.rs
│       └── ci_optimizer.rs
├── .github/workflows/ci.yml
├── Cargo.toml
└── README.md
```

## Testing

```bash
# Run all tests
cargo test --all-targets

# With clippy
cargo clippy --all-targets -- -D warnings

# Check formatting
cargo fmt --all -- --check

# Run examples
cargo run --example basic_monitoring
cargo run --example ci_optimizer
```

## License

MIT

## Contributing

PRs welcome! Check our CI pipeline for standards.

---

_Built for the uv ecosystem. `uv-cache-guardian` is not affiliated with Astral or the uv project._
