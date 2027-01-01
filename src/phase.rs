//! Phase detection from the crackle-runtime model.
//!
//! Phases:
//! - `PreTransition` — cache growing fast, proactive pruning suggested
//! - `Transitioning` — disk at critical levels, aggressive eviction needed
//! - `PostTransition` — cache just pruned, recovery monitoring
//! - `Stable` — no action needed

use serde::{Deserialize, Serialize};

/// Resource phases modeled after crackle-runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResourcePhase {
    /// Cache is stable, no action needed.
    Stable,
    /// Cache growing fast — proactive pruning recommended.
    PreTransition,
    /// Disk at critical levels — aggressive eviction needed.
    Transitioning,
    /// Cache just pruned — monitoring recovery.
    PostTransition,
}

impl ResourcePhase {
    /// Human-readable label.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Stable => "Stable",
            Self::PreTransition => "PreTransition",
            Self::Transitioning => "Transitioning",
            Self::PostTransition => "PostTransition",
        }
    }

    /// Emoji representation.
    pub fn emoji(&self) -> &'static str {
        match self {
            Self::Stable => "✅",
            Self::PreTransition => "⚠️",
            Self::Transitioning => "🔥",
            Self::PostTransition => "🔄",
        }
    }

    /// Whether eviction actions are recommended in this phase.
    pub fn requires_action(&self) -> bool {
        matches!(self, Self::PreTransition | Self::Transitioning)
    }
}

/// Phase detector — determines the current resource phase based on cache usage,
/// growth rate, and whether a pruning event just occurred.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PhaseDetector {
    /// Disk utilization thresholds for phase transitions.
    pub pre_transition_threshold: f64, // e.g., 0.70 = 70%
    pub transitioning_threshold: f64, // e.g., 0.90 = 90%
    /// Whether a prune has recently been performed.
    pub recently_pruned: bool,
    /// Cached growth rate in bytes/sec (positive = growing).
    pub growth_rate_bytes_per_sec: f64,
}

impl Default for PhaseDetector {
    fn default() -> Self {
        Self {
            pre_transition_threshold: 0.70,
            transitioning_threshold: 0.90,
            recently_pruned: false,
            growth_rate_bytes_per_sec: 0.0,
        }
    }
}

impl PhaseDetector {
    /// Create a new phase detector with custom thresholds.
    pub fn new(pre_transition_threshold: f64, transitioning_threshold: f64) -> Self {
        assert!(
            pre_transition_threshold < transitioning_threshold,
            "pre_transition_threshold must be < transitioning_threshold"
        );
        Self {
            pre_transition_threshold,
            transitioning_threshold,
            ..Default::default()
        }
    }

    /// Detect the current phase based on disk utilization and growth rate.
    ///
    /// `disk_utilization`: current cache size / max disk budget (0.0–1.0+).
    pub fn detect(&self, disk_utilization: f64) -> ResourcePhase {
        if self.recently_pruned {
            return ResourcePhase::PostTransition;
        }

        // An unknown (NaN) utilisation is never reported as stable.
        if disk_utilization.is_nan() || disk_utilization >= self.transitioning_threshold {
            ResourcePhase::Transitioning
        } else if disk_utilization >= self.pre_transition_threshold {
            // In PreTransition, we check growth rate for confirmation
            if self.growth_rate_bytes_per_sec > 0.0 {
                ResourcePhase::PreTransition
            } else {
                // Not growing fast; treat as stable
                ResourcePhase::Stable
            }
        } else {
            ResourcePhase::Stable
        }
    }

    /// Mark that a prune has been performed.
    pub fn mark_pruned(&mut self) {
        self.recently_pruned = true;
    }

    /// Reset the recently-pruned flag (transition from PostTransition).
    pub fn clear_pruned(&mut self) {
        self.recently_pruned = false;
    }

    /// Update the measured growth rate.
    pub fn set_growth_rate(&mut self, bytes_per_sec: f64) {
        self.growth_rate_bytes_per_sec = bytes_per_sec;
    }

    /// Get recommended action string based on phase.
    pub fn recommended_action(&self, phase: ResourcePhase) -> &'static str {
        match phase {
            ResourcePhase::Stable => "No action needed",
            ResourcePhase::PreTransition => {
                "Proactive pruning recommended — consider warming shared dependencies"
            }
            ResourcePhase::Transitioning => {
                "Aggressive eviction needed — run eviction strategy immediately"
            }
            ResourcePhase::PostTransition => "Monitor recovery — cache was recently pruned",
        }
    }

    /// Provide a detailed phase report.
    pub fn report(&self, disk_utilization: f64) -> PhaseReport {
        let phase = self.detect(disk_utilization);
        PhaseReport {
            phase,
            disk_utilization,
            growth_rate_bytes_per_sec: self.growth_rate_bytes_per_sec,
            recently_pruned: self.recently_pruned,
            pre_transition_threshold: self.pre_transition_threshold,
            transitioning_threshold: self.transitioning_threshold,
            action: self.recommended_action(phase).to_string(),
        }
    }
}

/// Detailed phase report.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PhaseReport {
    pub phase: ResourcePhase,
    pub disk_utilization: f64,
    pub growth_rate_bytes_per_sec: f64,
    pub recently_pruned: bool,
    pub pre_transition_threshold: f64,
    pub transitioning_threshold: f64,
    pub action: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_stable_phase() {
        let detector = PhaseDetector::default();
        let phase = detector.detect(0.50);
        assert_eq!(phase, ResourcePhase::Stable);
    }

    #[test]
    fn test_pre_transition_with_growth() {
        let detector = PhaseDetector {
            growth_rate_bytes_per_sec: 10_000_000.0, // 10 MB/s
            ..Default::default()
        };
        let phase = detector.detect(0.80);
        assert_eq!(phase, ResourcePhase::PreTransition);
    }

    #[test]
    fn test_pre_transition_no_growth_stable() {
        let detector = PhaseDetector {
            growth_rate_bytes_per_sec: 0.0,
            ..Default::default()
        };
        let phase = detector.detect(0.80);
        assert_eq!(phase, ResourcePhase::Stable);
    }

    #[test]
    fn test_transitioning() {
        let detector = PhaseDetector::default();
        let phase = detector.detect(0.95);
        assert_eq!(phase, ResourcePhase::Transitioning);
    }

    #[test]
    fn test_post_transition() {
        let detector = PhaseDetector {
            recently_pruned: true,
            ..Default::default()
        };
        let phase = detector.detect(0.50);
        assert_eq!(phase, ResourcePhase::PostTransition);
    }

    #[test]
    fn test_post_transition_even_at_high_util() {
        let detector = PhaseDetector {
            recently_pruned: true,
            ..Default::default()
        };
        let phase = detector.detect(0.95);
        assert_eq!(phase, ResourcePhase::PostTransition);
    }

    #[test]
    fn test_requires_action() {
        assert!(!ResourcePhase::Stable.requires_action());
        assert!(ResourcePhase::PreTransition.requires_action());
        assert!(ResourcePhase::Transitioning.requires_action());
        assert!(!ResourcePhase::PostTransition.requires_action());
    }

    #[test]
    fn test_mark_and_clear_pruned() {
        let mut detector = PhaseDetector::default();
        assert!(!detector.recently_pruned);
        detector.mark_pruned();
        assert!(detector.recently_pruned);
        detector.clear_pruned();
        assert!(!detector.recently_pruned);
    }

    #[test]
    fn test_custom_thresholds() {
        let detector = PhaseDetector::new(0.50, 0.75);
        assert_eq!(detector.pre_transition_threshold, 0.50);
        assert_eq!(detector.transitioning_threshold, 0.75);
    }

    #[test]
    #[should_panic]
    fn test_invalid_thresholds() {
        PhaseDetector::new(0.80, 0.50);
    }

    #[test]
    fn test_recommended_actions() {
        let detector = PhaseDetector::default();
        assert!(detector
            .recommended_action(ResourcePhase::Stable)
            .contains("No action"));
        assert!(detector
            .recommended_action(ResourcePhase::PreTransition)
            .contains("Proactive pruning"));
        assert!(detector
            .recommended_action(ResourcePhase::Transitioning)
            .contains("Aggressive eviction"));
        assert!(detector
            .recommended_action(ResourcePhase::PostTransition)
            .contains("Monitor"));
    }

    #[test]
    fn test_phase_report() {
        let detector = PhaseDetector {
            growth_rate_bytes_per_sec: 5_000_000.0,
            ..Default::default()
        };
        let report = detector.report(0.85);
        assert_eq!(report.phase, ResourcePhase::PreTransition);
        assert_eq!(report.disk_utilization, 0.85);
        assert!(report.action.contains("pruning"));
    }

    #[test]
    fn test_phase_labels_and_emojis() {
        assert_eq!(ResourcePhase::Stable.label(), "Stable");
        assert_eq!(ResourcePhase::Stable.emoji(), "✅");
        assert_eq!(ResourcePhase::PreTransition.label(), "PreTransition");
        assert_eq!(ResourcePhase::Transitioning.label(), "Transitioning");
        assert_eq!(ResourcePhase::PostTransition.label(), "PostTransition");
    }
}
