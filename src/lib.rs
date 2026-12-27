//! `uv-cache-guardian` — resource-aware caching for `uv` package management.
//!
//! uv is fast. This makes it smart about resources. Your CI cache budget is $50/month.
//! This keeps it there.
//!
//! The guardian applies three conservation laws:
//!
//! 1. **Disk budget** — default 5 GB for the uv cache directory
//! 2. **Bandwidth budget** — default 10 GB downloaded per day
//! 3. **Time budget** — default 5 minutes per CI run
//!
//! It detects resource phases via the `crackle-runtime` phase model:
//! - `PreTransition` → cache growing fast, proactive pruning
//! - `Transitioning` → disk at critical levels, aggressive eviction
//! - `PostTransition` → cache just pruned, recovery monitoring
//!
//! Intelligent eviction uses KL divergence between project dependency profiles
//! to decide which packages to evict first.

pub mod ci;
pub mod cli;
pub mod conservation;
pub mod eviction;
pub mod monitor;
pub mod phase;
pub mod snapshot;

pub use ci::{CiOptimizer, PrHistory};
pub use cli::Cli;
pub use conservation::ConservationLaw;
pub use eviction::{DependencyProfile, EvictionStrategy, ProjectProfile};
pub use monitor::{BandwidthBudget, Budget, CacheGuardian, CacheStats, DiskBudget, TimeBudget};
pub use phase::{PhaseDetector, ResourcePhase};
pub use snapshot::CacheSnapshot;
