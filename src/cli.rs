//! CLI interface for uv-cache-guardian using clap.

use std::path::PathBuf;

use clap::{Parser, Subcommand};

/// uv-cache-guardian — resource-aware caching for uv package management.
///
/// uv is fast. This makes it smart about resources.
/// Your CI cache budget is $50/month. This keeps it there.
#[derive(Parser, Debug)]
#[command(name = "uv-cache-guardian")]
#[command(version, about)]
#[command(long_about = None)]
pub struct Cli {
    /// Path to uv's cache directory.
    #[arg(short, long, global = true, default_value = "~/.cache/uv")]
    pub cache_path: PathBuf,

    /// Maximum disk cache size (e.g., "5GB", "500MB").
    #[arg(long, default_value = "5GB", global = true)]
    pub max_disk: String,

    /// Not supported: bandwidth is not measured.
    #[arg(long, global = true, hide = true)]
    pub max_bandwidth: Option<String>,

    /// Not supported: run time is not measured.
    #[arg(long, global = true, hide = true)]
    pub max_time_secs: Option<u64>,

    /// Output format: "text", "json", or "csv"
    #[arg(long, default_value = "text", global = true)]
    pub format: String,

    /// Enable verbose logging.
    #[arg(short, long, global = true)]
    pub verbose: bool,

    /// Output file for snapshot.
    #[arg(short, long, global = true)]
    pub output: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Check current cache status and conservation laws.
    Check {
        /// Path to project dependency files (uv.lock, requirements.txt, etc.)
        #[arg(short, long)]
        projects: Vec<PathBuf>,
    },
    /// Analyze CI history and suggest cache warming.
    Analyze {
        /// Path to CI history CSV file.
        #[arg(short = 'i', long)]
        history: PathBuf,
    },
    /// Evict packages from cache based on dependency profiles.
    Evict {
        /// Path to project dependency files.
        #[arg(short, long)]
        projects: Vec<PathBuf>,

        /// Target bytes to free (e.g., "1GB", "500MB").
        #[arg(short, long, hide = true)]
        target: Option<String>,
    },
    /// Generate a snapshot of current state.
    Snapshot,
    /// Print a summary report.
    Status,
}

/// Parse a human-readable size string like "5GB", "500MB", "1.5GB" into bytes.
pub fn parse_size(size_str: &str) -> Result<u64, String> {
    let size_str = size_str.trim().to_uppercase();
    let (num_str, unit) = if size_str.ends_with("GB") {
        (&size_str[..size_str.len() - 2], 1_073_741_824u64) // GiB
    } else if size_str.ends_with("MB") {
        (&size_str[..size_str.len() - 2], 1_048_576u64)
    } else if size_str.ends_with("KB") {
        (&size_str[..size_str.len() - 2], 1024u64)
    } else if size_str.ends_with('B') {
        (&size_str[..size_str.len() - 1], 1u64)
    } else {
        (size_str.as_str(), 1u64)
    };

    let num: f64 = num_str
        .trim()
        .parse()
        .map_err(|_| format!("Invalid size: {}", size_str))?;
    let bytes = num * unit as f64;
    if !(bytes >= 0.0 && bytes < u64::MAX as f64) {
        return Err(format!("Invalid size: {}", size_str));
    }
    Ok(bytes as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_size_gb() {
        assert_eq!(parse_size("5GB").unwrap(), 5 * 1_073_741_824);
    }

    #[test]
    fn test_parse_size_mb() {
        assert_eq!(parse_size("500MB").unwrap(), 500 * 1_048_576);
    }

    #[test]
    fn test_parse_size_kb() {
        assert_eq!(parse_size("100KB").unwrap(), 100 * 1024);
    }

    #[test]
    fn test_parse_size_bytes() {
        assert_eq!(parse_size("1024B").unwrap(), 1024);
    }

    #[test]
    fn test_parse_size_lowercase() {
        assert_eq!(parse_size("2gb").unwrap(), 2 * 1_073_741_824);
    }

    #[test]
    fn test_parse_size_invalid() {
        assert!(parse_size("xyz").is_err());
    }

    #[test]
    fn test_parse_size_decimal() {
        assert_eq!(parse_size("1.5GB").unwrap(), 1_610_612_736); // 1.5 GiB
    }

    #[test]
    fn test_cli_parse_check() {
        use clap::CommandFactory;
        Cli::command().debug_assert();
    }

    #[test]
    fn test_parse_size_blank() {
        assert!(parse_size("").is_err());
    }
}
