//! Basic monitoring example — measure uv cache and check conservation laws.
//!
//! ```bash
//! cargo run --example basic_monitoring
//! ```

use std::path::Path;

use uv_cache_guardian::conservation::ConservationChecker;
use uv_cache_guardian::monitor::CacheGuardian;
use uv_cache_guardian::phase::PhaseDetector;

fn main() {
    // Default uv cache path
    let cache_path = home_cache_path().unwrap_or_else(|| Path::new("~/.cache/uv").to_path_buf());
    let guardian = CacheGuardian::new(&cache_path);

    println!("🔍 uv-cache-guardian — Basic Monitoring\n");

    // 1. Measure current cache
    match guardian.measure() {
        Ok(stats) => {
            println!("📦 Cache Statistics:");
            println!(
                "   Size: {}",
                CacheGuardian::format_bytes(stats.cache_size_bytes)
            );
            println!("   Files: {}", stats.file_count);
            println!("   Packages: {}", stats.package_count);
            println!();

            // 2. Check conservation laws
            let disk_limit = guardian.budget.disk.max_bytes;
            let bw_limit = guardian.budget.bandwidth.max_bytes_per_day;
            let time_limit = guardian.budget.time.max_seconds;

            let results = ConservationChecker::check_all(
                stats.cache_size_bytes,
                disk_limit,
                0, // no bandwidth tracking yet
                bw_limit,
                0, // no active run
                time_limit,
            );

            println!("⚖️  Conservation Laws:");
            for r in &results {
                println!("   {}", r.message);
            }
            println!();

            // 3. Detect phase
            let disk_util = stats.cache_size_bytes as f64 / disk_limit as f64;
            let detector = PhaseDetector::default();
            let phase = detector.detect(disk_util);

            println!("🔮 Resource Phase: {} {}", phase.emoji(), phase.label());
            println!("   Action: {}", detector.recommended_action(phase));
        }
        Err(e) => {
            eprintln!("❌ Failed to measure cache: {}", e);
        }
    }
}

fn home_cache_path() -> Option<std::path::PathBuf> {
    let home = std::env::var("HOME").ok()?;
    Some(Path::new(&home).join(".cache/uv"))
}
