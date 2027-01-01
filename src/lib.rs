//! `uv-cache-guardian` — resource-aware caching for `uv` package management.
//!
//! It measures the size of the uv cache against a disk budget (default 5 GB),
//! and compares project dependency lists with KL divergence to say which
//! packages only one project uses. It removes nothing.
//!
//! There are also types for a bandwidth and a time budget, but this crate does
//! not measure either: the caller supplies the numbers.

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

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
