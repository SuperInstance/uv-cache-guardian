//! CI optimization example — detect overlapping downloads and suggest cache warming.
//!
//! ```bash
//! cargo run --example ci_optimizer
//! ```

use uv_cache_guardian::ci::{CiOptimizer, PrHistory, PrRecord};

fn main() {
    println!("🚀 uv-cache-guardian — CI Optimizer Example\n");

    // Simulate CI history
    let mut history = PrHistory::new();

    // PR 1: Adds pandas support
    history.add(PrRecord {
        pr_id: "PR-1234".to_string(),
        timestamp: chrono::Utc::now(),
        packages_downloaded: vec![
            "numpy".into(),
            "pandas".into(),
            "python-dateutil".into(),
            "pytz".into(),
        ],
        total_bytes: 45_000_000,
        duration_seconds: 45,
        cache_warmed: false,
    });

    // PR 2: Adds ML pipeline
    history.add(PrRecord {
        pr_id: "PR-1235".to_string(),
        timestamp: chrono::Utc::now(),
        packages_downloaded: vec![
            "numpy".into(),
            "scipy".into(),
            "scikit-learn".into(),
            "joblib".into(),
        ],
        total_bytes: 85_000_000,
        duration_seconds: 90,
        cache_warmed: false,
    });

    // PR 3: Adds web framework
    history.add(PrRecord {
        pr_id: "PR-1236".to_string(),
        timestamp: chrono::Utc::now(),
        packages_downloaded: vec![
            "flask".into(),
            "requests".into(),
            "jinja2".into(),
            "werkzeug".into(),
            "numpy".into(), // numpy again!
        ],
        total_bytes: 30_000_000,
        duration_seconds: 35,
        cache_warmed: false,
    });

    let optimizer = CiOptimizer::new(history);
    let report = optimizer.report();

    println!("📊 CI Optimization Report");
    println!("========================");
    println!("Total CI runs analyzed: {}", report.total_records);
    println!("Total package downloads: {}", report.total_downloads);
    println!();

    println!("🏆 Top Most-Downloaded Packages:");
    for (i, (pkg, count)) in report.top_packages.iter().enumerate() {
        println!("  {}. {} ({} downloads)", i + 1, pkg, count);
    }
    println!();

    println!("🔁 Overlapping Packages (same pkg, multiple PRs):");
    for pkg in &report.overlapping_packages {
        println!("  • {}", pkg);
    }
    println!();

    println!("🔥 Cache Warming Suggestions:");
    for suggestion in &report.warming_suggestions {
        println!("  📦 {}", suggestion.package);
        println!("     PRs affected: {}", suggestion.affected_prs.join(", "));
        println!(
            "     Estimated savings: {}",
            byte_size(suggestion.estimated_savings_bytes)
        );
        println!("     💡 {}", suggestion.suggestion);
        println!();
    }

    println!(
        "💰 Total estimated savings: {}",
        byte_size(report.estimated_savings_bytes)
    );
    println!();
    println!("💡 Tip: Pre-warm these packages in your CI cache to reduce download times.");
}

fn byte_size(bytes: u64) -> String {
    if bytes >= 1_073_741_824 {
        format!("{:.2} GB", bytes as f64 / 1_073_741_824.0)
    } else if bytes >= 1_048_576 {
        format!("{:.2} MB", bytes as f64 / 1_048_576.0)
    } else if bytes >= 1024 {
        format!("{:.2} KB", bytes as f64 / 1024.0)
    } else {
        format!("{} B", bytes)
    }
}
