//! uv-cache-guardian — resource-aware caching for uv package management.
//!
//! This binary provides a CLI interface for monitoring uv's cache, enforcing
//! conservation laws, detecting resource phases, and optimizing CI pipelines.

use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use log::{info, warn};

use uv_cache_guardian::ci::{CiOptimizer, PrHistory, PrRecord};
use uv_cache_guardian::cli::{parse_size, Cli, Commands};
use uv_cache_guardian::conservation::ConservationChecker;
use uv_cache_guardian::eviction::{DependencyProfile, EvictionStrategy, ProjectProfile};
use uv_cache_guardian::monitor::CacheGuardian;
use uv_cache_guardian::phase::PhaseDetector;
use uv_cache_guardian::snapshot::SnapshotBuilder;

fn main() -> Result<()> {
    let cli = Cli::parse();

    if cli.verbose {
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    }

    // Resolve cache path
    let cache_path = resolve_cache_path(&cli.cache_path)?;

    // Parse sizes
    let max_disk = parse_size(&cli.max_disk).map_err(|e| anyhow::anyhow!("{}", e))?;
    let _max_bandwidth = parse_size(&cli.max_bandwidth).map_err(|e| anyhow::anyhow!("{}", e))?; // used below

    // Build guardian with custom budgets
    let mut guardian = CacheGuardian::new(&cache_path);
    guardian.budget.disk.max_bytes = max_disk;
    guardian.budget.bandwidth.max_bytes_per_day =
        parse_size(&cli.max_bandwidth).map_err(|e| anyhow::anyhow!("{}", e))?;
    guardian.budget.time.max_seconds = cli.max_time_secs;

    // If no subcommand, default to status
    match &cli.command {
        Some(Commands::Check { projects }) => cmd_check(&guardian, projects, &cli)?,
        Some(Commands::Analyze { history }) => cmd_analyze(history, &cli)?,
        Some(Commands::Evict { projects, target }) => cmd_evict(&guardian, projects, target, &cli)?,
        Some(Commands::Snapshot) => cmd_snapshot(&guardian, &cli)?,
        Some(Commands::Status) | None => cmd_status(&guardian, &cli)?,
    }

    Ok(())
}

fn resolve_cache_path(path: &std::path::Path) -> Result<PathBuf> {
    let path_str = path.to_string_lossy().to_string();
    if path_str.starts_with('~') {
        let home = std::env::var("HOME")
            .map_err(|_| anyhow::anyhow!("Cannot expand ~ without HOME env var"))?;
        Ok(PathBuf::from(path_str.replacen('~', &home, 1)))
    } else {
        Ok(path.to_path_buf())
    }
}

fn cmd_status(guardian: &CacheGuardian, cli: &Cli) -> Result<()> {
    info!(
        "Checking cache status at: {}",
        guardian.cache_path.display()
    );

    let stats = guardian.measure()?;

    // Conservation checks
    let conservation = ConservationChecker::check_all(
        stats.cache_size_bytes,
        guardian.budget.disk.max_bytes,
        guardian.budget.bandwidth.bytes_today,
        guardian.budget.bandwidth.max_bytes_per_day,
        0, // no active run
        guardian.budget.time.max_seconds,
    );

    // Phase detection
    let disk_util = stats.cache_size_bytes as f64 / guardian.budget.disk.max_bytes as f64;
    let detector = PhaseDetector::default();
    let phase_report = detector.report(disk_util);

    match cli.format.as_str() {
        "json" => {
            let snapshot = SnapshotBuilder::new("cli-status")
                .reason("status check")
                .stats(stats)
                .conservation(conservation)
                .phase(phase_report)
                .build()?;
            println!("{}", snapshot.to_json_pretty()?);
        }
        "csv" => {
            println!("resource,current,limit,utilization_pct,satisfied");
            for r in &conservation {
                println!(
                    "{},{},{},{},{}",
                    r.law.label(),
                    r.current,
                    r.limit,
                    r.utilization_pct,
                    r.satisfied,
                );
            }
        }
        _ => {
            println!("{}", guardian.summary(&stats));
            println!(
                "Phase: {} {}",
                phase_report.phase.emoji(),
                phase_report.phase.label()
            );
            println!("Action: {}", phase_report.action);
            println!();
            for r in &conservation {
                println!("{}", r.message);
            }
        }
    }

    Ok(())
}

fn cmd_check(guardian: &CacheGuardian, projects: &[PathBuf], cli: &Cli) -> Result<()> {
    info!("Running conservation check...");
    cmd_status(guardian, cli)?;

    if !projects.is_empty() {
        info!(
            "Analyzing {} project dependency profiles...",
            projects.len()
        );
        let profiles = load_project_profiles(projects)?;
        if !profiles.is_empty() {
            let ranked = EvictionStrategy::rank_eviction_candidates(&profiles);
            println!("\n📊 Project profile analysis:");
            for (i, (profile, score)) in ranked.iter().enumerate() {
                println!(
                    "  {}. {} — eviction score: {:.4}, cache: {}",
                    i + 1,
                    profile.name,
                    score,
                    CacheGuardian::format_bytes(profile.cache_size_bytes)
                );
            }
        }
    }

    Ok(())
}

fn cmd_evict(
    guardian: &CacheGuardian,
    projects: &[PathBuf],
    target: &str,
    _cli: &Cli,
) -> Result<()> {
    let target_bytes = parse_size(target).map_err(|e| anyhow::anyhow!("{}", e))?;

    let profiles = load_project_profiles(projects)?;
    if profiles.is_empty() {
        anyhow::bail!("No project profiles loaded. Provide valid dependency files.");
    }

    let evictions = EvictionStrategy::select_evictions(&profiles, target_bytes);
    let stats = guardian.measure()?;

    println!(
        "🔍 Cache size before: {}",
        CacheGuardian::format_bytes(stats.cache_size_bytes)
    );
    println!(
        "🎯 Target to free: {}",
        CacheGuardian::format_bytes(target_bytes)
    );
    println!(
        "\n📋 Eviction candidates ({}/{} packages):",
        evictions.len(),
        target_bytes
    );

    for (i, pkg) in evictions.iter().enumerate().take(20) {
        println!("  {}. {}", i + 1, pkg);
    }

    if evictions.len() > 20 {
        println!("  ... and {} more", evictions.len() - 20);
    }

    println!("\n⚠️  To apply: run `uv cache prune` or remove the listed packages manually.");
    Ok(())
}

fn cmd_analyze(history_path: &PathBuf, cli: &Cli) -> Result<()> {
    let mut rdr = csv::ReaderBuilder::new()
        .flexible(true)
        .from_path(history_path)
        .map_err(|e| anyhow::anyhow!("Failed to read CSV history: {}", e))?;

    let mut history = PrHistory::new();

    for result in rdr.records() {
        let record = result.map_err(|e| anyhow::anyhow!("CSV parse error: {}", e))?;
        let pr_id = record.get(0).unwrap_or("unknown").to_string();
        let packages: Vec<String> = record
            .get(1)
            .unwrap_or("")
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let bytes: u64 = record.get(2).unwrap_or("0").parse().unwrap_or(0);
        let duration: u64 = record.get(3).unwrap_or("0").parse().unwrap_or(0);

        history.add(PrRecord {
            pr_id,
            timestamp: chrono::Utc::now(),
            packages_downloaded: packages,
            total_bytes: bytes,
            duration_seconds: duration,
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
            println!(
                "Estimated savings: {}",
                CacheGuardian::format_bytes(report.estimated_savings_bytes)
            );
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
                println!(
                    "  🔥 {} — save {}",
                    suggestion.suggestion,
                    CacheGuardian::format_bytes(suggestion.estimated_savings_bytes)
                );
            }
        }
    }

    Ok(())
}

fn cmd_snapshot(guardian: &CacheGuardian, cli: &Cli) -> Result<()> {
    let stats = guardian.measure()?;

    let conservation = ConservationChecker::check_all(
        stats.cache_size_bytes,
        guardian.budget.disk.max_bytes,
        guardian.budget.bandwidth.bytes_today,
        guardian.budget.bandwidth.max_bytes_per_day,
        0,
        guardian.budget.time.max_seconds,
    );

    let disk_util = stats.cache_size_bytes as f64 / guardian.budget.disk.max_bytes as f64;
    let detector = PhaseDetector::default();
    let phase_report = detector.report(disk_util);

    let snapshot = SnapshotBuilder::new("cli-snapshot")
        .reason("manual snapshot")
        .stats(stats)
        .conservation(conservation)
        .phase(phase_report)
        .build()?;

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
        if !path.exists() {
            warn!("Project file not found: {}", path.display());
            continue;
        }

        let content = std::fs::read_to_string(path)?;
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| path.to_string_lossy().to_string());

        // Parse packages from dependency files (simple line-by-line for requirements.txt / uv.lock)
        let packages: Vec<(String, u64)> = content
            .lines()
            .filter(|line| {
                let line = line.trim();
                !line.is_empty()
                    && !line.starts_with('#')
                    && !line.starts_with("//")
                    && !line.starts_with('[')
                    && !line.starts_with("version")
                    && !line.starts_with("resolution")
                    && !line.starts_with("requires")
                // Skip common dep file headers/metadata
            })
            .filter_map(|line| {
                // Handle "package==version" or "package>=version" format
                let pkg = line
                    .split(['=', '>', '<', '~', '!', '@', ';'])
                    .next()
                    .unwrap_or(line)
                    .trim()
                    .to_string();
                if pkg.is_empty() || pkg.contains(' ') || pkg.contains('\t') {
                    None
                } else {
                    Some((pkg, 1u64))
                }
            })
            .collect();

        if packages.is_empty() {
            warn!("No packages found in: {}", path.display());
            continue;
        }

        let profile = DependencyProfile::from_counts(packages);
        let project = ProjectProfile::new(name, profile, 1_000_000); // default 1MB estimate

        profiles.push(project);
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
        assert!(result.is_ok()); // should warn, not error
        let profiles = result.unwrap();
        assert!(profiles.is_empty());
    }
}
