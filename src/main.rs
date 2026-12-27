//! uv-cache-guardian — resource-aware caching for uv package management.
//!
//! This binary provides a CLI interface for monitoring uv's cache, enforcing
//! conservation laws, detecting resource phases, and optimizing CI pipelines.

use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use log::info;

use uv_cache_guardian::ci::{CiOptimizer, PrHistory, PrRecord};
use uv_cache_guardian::cli::{parse_size, Cli, Commands};
use uv_cache_guardian::conservation::ConservationChecker;
use uv_cache_guardian::eviction::{
    parse_packages, DependencyProfile, EvictionStrategy, ProjectProfile,
};
use uv_cache_guardian::monitor::CacheGuardian;
use uv_cache_guardian::phase::PhaseDetector;
use uv_cache_guardian::snapshot::{CacheSnapshot, SnapshotBuilder};

fn main() -> Result<()> {
    let cli = Cli::parse();

    if cli.verbose {
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    }

    // Resolve cache path
    let cache_path = resolve_cache_path(&cli.cache_path)?;

    // Parse sizes
    let max_disk = parse_size(&cli.max_disk).map_err(anyhow::Error::msg)?;
    if max_disk == 0 {
        anyhow::bail!("--max-disk must be more than 0");
    }
    if cli.max_bandwidth.is_some() || cli.max_time_secs.is_some() {
        anyhow::bail!("--max-bandwidth and --max-time-secs are not supported: neither is measured");
    }
    if !["text", "json", "csv"].contains(&cli.format.as_str()) {
        anyhow::bail!("--format must be text, json or csv");
    }

    let mut guardian = CacheGuardian::new(&cache_path);
    guardian.budget.disk.max_bytes = max_disk;

    match &cli.command {
        Some(Commands::Check { projects }) => cmd_check(&guardian, projects, &cli)?,
        Some(Commands::Analyze { history }) => cmd_analyze(history, &cli)?,
        Some(Commands::Evict { projects, target }) => {
            if target.is_some() {
                anyhow::bail!("--target is not supported: package sizes are not measured");
            }
            cmd_evict(projects)?
        }
        Some(Commands::Snapshot) => cmd_snapshot(&guardian, &cli)?,
        Some(Commands::Status) | None => {
            cmd_status(&guardian, &cli)?;
        }
    }

    Ok(())
}

fn resolve_cache_path(path: &std::path::Path) -> Result<PathBuf> {
    let path_str = path.to_string_lossy().to_string();
    if path_str == "~" || path_str.starts_with("~/") {
        let home = std::env::var("HOME")
            .map_err(|_| anyhow::anyhow!("Cannot expand ~ without HOME env var"))?;
        Ok(PathBuf::from(path_str.replacen('~', &home, 1)))
    } else {
        Ok(path.to_path_buf())
    }
}

/// Measures the cache and checks the disk budget, the only one measured.
fn status_snapshot(guardian: &CacheGuardian, source: &str, reason: &str) -> Result<CacheSnapshot> {
    info!(
        "Checking cache status at: {}",
        guardian.cache_path.display()
    );
    let stats = guardian.measure()?;
    let max = guardian.budget.disk.max_bytes;
    let disk = ConservationChecker::check_disk(stats.cache_size_bytes, max);
    let phase = PhaseDetector::default().report(stats.cache_size_bytes as f64 / max as f64);
    SnapshotBuilder::new(source)
        .reason(reason)
        .stats(stats)
        .conservation(vec![disk])
        .phase(phase)
        .build()
}

/// Returns whether the disk budget is met.
fn cmd_status(guardian: &CacheGuardian, cli: &Cli) -> Result<bool> {
    let snapshot = status_snapshot(guardian, "cli-status", "status check")?;
    let met = snapshot.conservation.iter().all(|r| r.satisfied);

    let text = match cli.format.as_str() {
        "json" => snapshot.to_json_pretty()?,
        "csv" => {
            let mut rows = vec!["resource,current,limit,utilization_pct,satisfied".to_string()];
            for r in &snapshot.conservation {
                rows.push(format!(
                    "{},{},{},{},{}",
                    r.law.label(),
                    r.current,
                    r.limit,
                    r.utilization_pct,
                    r.satisfied,
                ));
            }
            rows.join("\n")
        }
        _ => {
            let phase = &snapshot.phase;
            let mut lines = vec![
                format!(
                    "📦 Cache: {} / {}",
                    CacheGuardian::format_bytes(snapshot.stats.cache_size_bytes),
                    CacheGuardian::format_bytes(guardian.budget.disk.max_bytes),
                ),
                format!("Phase: {} {}", phase.phase.emoji(), phase.phase.label()),
                format!("Action: {} (growth is not measured)", phase.action),
                String::new(),
            ];
            lines.extend(snapshot.conservation.iter().map(|r| r.message.clone()));
            lines.push("🌐 Bandwidth: not measured".to_string());
            lines.push("⏱ Time: not measured".to_string());
            lines.join("\n")
        }
    };

    match &cli.output {
        Some(path) => std::fs::write(path, text + "\n")?,
        None => println!("{text}"),
    }
    Ok(met)
}

fn cmd_check(guardian: &CacheGuardian, projects: &[PathBuf], cli: &Cli) -> Result<()> {
    info!("Running conservation check...");
    let met = cmd_status(guardian, cli)?;

    // If project files provided, analyze dependency profiles
    if !projects.is_empty() {
        let profiles = load_project_profiles(projects)?;
        let ranked = EvictionStrategy::rank_eviction_candidates(&profiles);
        // Standard error keeps JSON and CSV output readable by programs.
        eprintln!("\n📊 Project profile analysis:");
        for (i, (profile, score)) in ranked.iter().enumerate() {
            eprintln!(
                "  {}. {} — eviction score: {:.4}",
                i + 1,
                profile.name,
                score
            );
        }
    }

    if !met {
        anyhow::bail!("the cache is over its disk budget");
    }
    Ok(())
}

fn cmd_evict(projects: &[PathBuf]) -> Result<()> {
    let profiles = load_project_profiles(projects)?;
    if profiles.is_empty() {
        anyhow::bail!("No project profiles loaded. Provide valid dependency files.");
    }

    // Sizes are not measured (0), so every unshared package is listed.
    let evictions = EvictionStrategy::select_evictions(&profiles, u64::MAX);

    println!(
        "📋 Packages used by only one of the {} project file(s): {}",
        profiles.len(),
        evictions.len()
    );
    for (i, pkg) in evictions.iter().enumerate() {
        println!("  {}. {}", i + 1, pkg);
    }
    println!("\n⚠️  Nothing was removed. To apply: `uv cache clean <package>`.");

    Ok(())
}

fn cmd_analyze(history_path: &PathBuf, cli: &Cli) -> Result<()> {
    let mut rdr = csv::ReaderBuilder::new()
        .flexible(true)
        .has_headers(false)
        .from_path(history_path)
        .map_err(|e| anyhow::anyhow!("Failed to read CSV history: {}", e))?;

    let mut history = PrHistory::new();
    for (row, result) in rdr.records().enumerate() {
        let record = result.map_err(|e| anyhow::anyhow!("CSV parse error: {}", e))?;
        // A header row is optional.
        if row == 0 && record.get(0).map(str::trim) == Some("pr_id") {
            continue;
        }
        if record.len() != 4 {
            anyhow::bail!(
                "row {}: expected pr_id,packages,total_bytes,duration_seconds",
                row + 1
            );
        }
        let number = |i: usize| -> Result<u64> {
            record[i]
                .trim()
                .parse()
                .map_err(|_| anyhow::anyhow!("row {}: not a whole number: {}", row + 1, &record[i]))
        };
        let pr_id = record[0].to_string();
        let packages: Vec<String> = record[1]
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();

        history.add(PrRecord {
            pr_id,
            timestamp: chrono::Utc::now(),
            packages_downloaded: packages,
            total_bytes: number(2)?,
            duration_seconds: number(3)?,
            cache_warmed: false,
        });
    }

    let optimizer = CiOptimizer::new(history);
    let report = optimizer.report();

    match cli.format.as_str() {
        "json" => {
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        _ => {
            println!("📊 CI Optimization Report");
            println!("========================");
            println!("Records analyzed: {}", report.total_records);
            println!("Total downloads: {}", report.total_downloads);
            println!();

            println!("Top packages:");
            for (pkg, count) in &report.top_packages {
                println!("  {} — downloaded {} times", pkg, count);
            }
            println!();

            println!("Overlapping packages (same pkg, multiple PRs):");
            for pkg in &report.overlapping_packages {
                println!("  {}", pkg);
            }
            println!();

            println!("Cache warming suggestions:");
            for suggestion in &report.warming_suggestions {
                println!("  🔥 {}", suggestion.suggestion);
            }
        }
    }

    Ok(())
}

fn cmd_snapshot(guardian: &CacheGuardian, cli: &Cli) -> Result<()> {
    let snapshot = status_snapshot(guardian, "cli-snapshot", "manual snapshot")?;

    if let Some(output_path) = &cli.output {
        snapshot.write_json(output_path)?;
        println!("✅ Snapshot written to: {}", output_path.display());
    } else {
        println!("{}", snapshot.to_json_pretty()?);
    }

    Ok(())
}

fn load_project_profiles(project_paths: &[PathBuf]) -> Result<Vec<ProjectProfile>> {
    let mut profiles = Vec::new();
    for path in project_paths {
        let content = std::fs::read_to_string(path)
            .map_err(|e| anyhow::anyhow!("cannot read {}: {}", path.display(), e))?;
        let name = path.display().to_string();
        let is_lock = path.extension().is_some_and(|e| e == "lock");
        if path.extension().is_some_and(|e| e == "toml") {
            anyhow::bail!("{name}: TOML project files are not supported; give uv.lock");
        }
        let (packages, skipped) = parse_packages(&content, is_lock);
        for line in skipped {
            eprintln!("warning: {name}: line not understood, left out: {line}");
        }
        if packages.is_empty() {
            anyhow::bail!("no packages found in {name}");
        }

        let profile = DependencyProfile::from_counts(packages.into_iter().map(|p| (p, 1)));
        // Size 0: not measured.
        profiles.push(ProjectProfile::new(name, profile, 0));
    }
    Ok(profiles)
}
#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn test_resolve_cache_path_expands_tilde() -> Result<()> {
        let home = std::env::var("HOME").unwrap();
        let resolved = resolve_cache_path(&PathBuf::from("~/.cache/uv"))?;
        assert!(resolved.to_string_lossy().contains(&home));
        Ok(())
    }

    #[test]
    fn test_resolve_cache_path_no_expand() -> Result<()> {
        let resolved = resolve_cache_path(&PathBuf::from("/tmp/uv-cache"))?;
        assert_eq!(resolved, PathBuf::from("/tmp/uv-cache"));
        Ok(())
    }

    #[test]
    fn test_load_project_profiles_requirements_txt() -> Result<()> {
        let tmp = TempDir::new()?;
        let req = tmp.path().join("requirements.txt");
        std::fs::write(&req, "numpy==1.26.0\npandas>=2.0.0\nflask~=3.0\n# comment")?;

        let profiles = load_project_profiles(&[req])?;
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].profile.total_packages, 3);
        Ok(())
    }

    #[test]
    fn test_load_project_profiles_missing_file() {
        let result = load_project_profiles(&[PathBuf::from("/nonexistent/req.txt")]);
        // A project left out would make its packages look unshared.
        assert!(result.is_err());
    }
}
