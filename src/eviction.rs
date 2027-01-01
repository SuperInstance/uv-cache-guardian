//! Intelligent cache eviction using KL divergence between project dependency profiles.
//!
//! Projects with similar dependencies share cache. Outliers — projects with unique or
//! unusual dependency profiles — get evicted first, since their packages are least
//! likely to be reused by other projects.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

/// A dependency profile represents a project's dependency set as a probability
/// distribution over package names.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DependencyProfile {
    /// Map of package name → relative frequency (0.0–1.0) summing to 1.0.
    pub distribution: BTreeMap<String, f64>,
    /// Total packages in this profile.
    pub total_packages: usize,
}

impl DependencyProfile {
    /// Create a new dependency profile from a list of packages with initial counts.
    /// Counts are normalized to a probability distribution.
    pub fn from_counts(packages: impl IntoIterator<Item = (String, u64)>) -> Self {
        let mut dist = BTreeMap::new();
        let mut total = 0u64;

        for (pkg, count) in packages {
            if count > 0 {
                *dist.entry(pkg.clone()).or_insert(0.0) += count as f64;
                total = total.saturating_add(count);
            }
        }

        // Normalize
        if total > 0 {
            for val in dist.values_mut() {
                *val /= total as f64;
            }
        }

        let total_packages = dist.len();
        Self {
            distribution: dist,
            total_packages,
        }
    }

    /// Create a profile where every package has equal probability (uniform).
    pub fn uniform(packages: &[String]) -> Self {
        let unique: std::collections::BTreeSet<&String> = packages.iter().collect();
        let n = unique.len() as f64;
        let mut dist = BTreeMap::new();
        if n > 0.0 {
            let prob = 1.0 / n;
            for &pkg in &unique {
                dist.insert(pkg.clone(), prob);
            }
        }
        Self {
            total_packages: unique.len(),
            distribution: dist,
        }
    }

    /// Get the set of package names in this profile.
    pub fn packages(&self) -> HashSet<&str> {
        self.distribution.keys().map(|s| s.as_str()).collect()
    }

    /// Check if this profile is empty.
    pub fn is_empty(&self) -> bool {
        self.distribution.is_empty()
    }
}

/// A project's full profile, including its path and dependency profile.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectProfile {
    /// Name or path of the project.
    pub name: String,
    /// The dependency profile.
    pub profile: DependencyProfile,
    /// Total size of this project's cached packages in bytes.
    pub cache_size_bytes: u64,
}

impl ProjectProfile {
    pub fn new(name: impl Into<String>, profile: DependencyProfile, cache_size_bytes: u64) -> Self {
        Self {
            name: name.into(),
            profile,
            cache_size_bytes,
        }
    }
}

/// Eviction strategy using KL divergence and similarity scoring.
#[derive(Debug, Clone)]
pub struct EvictionStrategy {
    /// Minimum KL divergence threshold to consider a project "outlier".
    /// Higher = more tolerant of differences.
    pub kl_threshold: f64,
    /// Smoothing factor for zero-probability packages (adds epsilon to all probs).
    pub smoothing: f64,
}

impl Default for EvictionStrategy {
    fn default() -> Self {
        Self {
            kl_threshold: 2.0,
            smoothing: 1e-10,
        }
    }
}

impl EvictionStrategy {
    /// Compute KL divergence D_KL(P || Q).
    ///
    /// KL(P || Q) = Σ P(i) * log(P(i) / Q(i))
    ///
    /// Returns f64::MAX if Q has zero probability for a package where P has non-zero.
    pub fn kl_divergence(p: &DependencyProfile, q: &DependencyProfile) -> f64 {
        let mut divergence = 0.0;

        for (pkg, p_prob) in &p.distribution {
            let q_prob = q.distribution.get(pkg).copied().unwrap_or(0.0);

            if *p_prob > 0.0 && q_prob == 0.0 {
                return f64::MAX; // infinite divergence
            }

            if *p_prob > 0.0 {
                divergence += p_prob * (*p_prob / q_prob.max(1e-30)).ln();
            }
        }

        divergence
    }

    /// Compute smooth KL divergence with smoothing to handle zero probabilities.
    pub fn kl_divergence_smoothed(
        p: &DependencyProfile,
        q: &DependencyProfile,
        smoothing: f64,
    ) -> f64 {
        // Build smoothed distributions
        let all_pkgs: HashSet<&str> = p
            .distribution
            .keys()
            .chain(q.distribution.keys())
            .map(|s| s.as_str())
            .collect();

        let n = all_pkgs.len() as f64;
        let p_smooth = |pkg: &str| {
            let prob = p.distribution.get(pkg).copied().unwrap_or(0.0);
            prob + smoothing / n
        };
        let q_smooth = |pkg: &str| {
            let prob = q.distribution.get(pkg).copied().unwrap_or(0.0);
            prob + smoothing / n
        };

        // Renormalize
        let p_total: f64 = all_pkgs.iter().map(|pkg| p_smooth(pkg)).sum();
        let q_total: f64 = all_pkgs.iter().map(|pkg| q_smooth(pkg)).sum();

        let mut divergence = 0.0;
        for pkg in &all_pkgs {
            let p_prob = p_smooth(pkg) / p_total;
            let q_prob = q_smooth(pkg) / q_total;

            if p_prob > 0.0 && q_prob > 0.0 {
                divergence += p_prob * (p_prob / q_prob).ln();
            }
        }

        divergence
    }

    /// Compute Jensen-Shannon divergence (symmetric, bounded).
    /// JS(P || Q) = 0.5 * KL(P || M) + 0.5 * KL(Q || M) where M = 0.5(P + Q)
    pub fn js_divergence(p: &DependencyProfile, q: &DependencyProfile) -> f64 {
        // Build the mixture distribution M = 0.5(P + Q)
        let all_pkgs: HashSet<&str> = p
            .distribution
            .keys()
            .chain(q.distribution.keys())
            .map(|s| s.as_str())
            .collect();

        let mut m = BTreeMap::new();
        for pkg in &all_pkgs {
            let p_prob = p.distribution.get(*pkg).copied().unwrap_or(0.0);
            let q_prob = q.distribution.get(*pkg).copied().unwrap_or(0.0);
            m.insert(pkg.to_string(), 0.5 * p_prob + 0.5 * q_prob);
        }

        let m_profile = DependencyProfile {
            distribution: m,
            total_packages: all_pkgs.len(),
        };

        let kl_pm = Self::kl_divergence_smoothed(p, &m_profile, 1e-12);
        let kl_qm = Self::kl_divergence_smoothed(q, &m_profile, 1e-12);
        0.5 * kl_pm + 0.5 * kl_qm
    }

    /// Compute the similarity between two profiles (1 / (1 + JS divergence)).
    pub fn similarity(p: &DependencyProfile, q: &DependencyProfile) -> f64 {
        let js = Self::js_divergence(p, q);
        1.0 / (1.0 + js)
    }

    /// Score a project for eviction priority. Higher score = evict first.
    ///
    /// A project is an eviction candidate if its average similarity to other
    /// projects is low (i.e., its dependencies are unusual).
    pub fn eviction_score(target: &ProjectProfile, others: &[ProjectProfile]) -> f64 {
        if others.is_empty() || target.profile.is_empty() {
            return 1.0; // evict isolated projects
        }

        let avg_similarity: f64 = others
            .iter()
            .map(|other| Self::similarity(&target.profile, &other.profile))
            .sum::<f64>()
            / others.len() as f64;

        // Scale by cache size: larger caches with unusual profiles get evicted first
        let size_factor = (target.cache_size_bytes as f64 / 1_000_000.0).max(1.0); // per MB
        (1.0 - avg_similarity) * size_factor
    }

    /// Rank projects by eviction priority. Returns sorted list of (project, score).
    pub fn rank_eviction_candidates(projects: &[ProjectProfile]) -> Vec<(ProjectProfile, f64)> {
        let mut scores: Vec<(ProjectProfile, f64)> = projects
            .iter()
            .enumerate()
            .map(|(i, project)| {
                let others: Vec<ProjectProfile> = projects
                    .iter()
                    .enumerate()
                    .filter(|(j, _)| *j != i)
                    .map(|(_, p)| p.clone())
                    .collect();
                let score = Self::eviction_score(project, &others);
                (project.clone(), score)
            })
            .collect();

        scores.sort_by(|a, b| b.1.total_cmp(&a.1));
        scores
    }

    /// Packages to evict to free about `target_bytes`, taking projects in
    /// ranked order. A package that any other project also uses is never
    /// listed. Each package is taken to be an equal share of its project's
    /// `cache_size_bytes`; with a size of 0 (not known) nothing counts towards
    /// the target.
    pub fn select_evictions(projects: &[ProjectProfile], target_bytes: u64) -> Vec<String> {
        let mut users: BTreeMap<&str, usize> = BTreeMap::new();
        for project in projects {
            for pkg in project.profile.distribution.keys() {
                *users.entry(pkg.as_str()).or_insert(0) += 1;
            }
        }
        let ranked = Self::rank_eviction_candidates(projects);
        let mut freed = 0u64;
        let mut evicted = Vec::new();

        for (project, _score) in &ranked {
            let share = project.cache_size_bytes / project.profile.distribution.len().max(1) as u64;
            for pkg in project.profile.distribution.keys() {
                if freed >= target_bytes {
                    return evicted;
                }
                if users.get(pkg.as_str()) == Some(&1) {
                    evicted.push(pkg.clone());
                    freed = freed.saturating_add(share);
                }
            }
        }

        evicted
    }
}

/// Package names listed in a `uv.lock` file or a requirements file, in the
/// normalised form of PEP 503, plus the lines that were not understood (such
/// as `-r other.txt` or a URL), which the caller should report.
pub fn parse_packages(content: &str, is_lock: bool) -> (Vec<String>, Vec<String>) {
    let mut names = std::collections::BTreeSet::new();
    let mut skipped = Vec::new();
    if is_lock {
        // One `[[package]]` table per package; the project itself has an
        // editable or virtual source and is left out.
        for table in content.split("[[package]]").skip(1) {
            let mut name = None;
            let mut local = false;
            for line in table.lines().take_while(|l| !l.starts_with('[')) {
                if let Some(value) = line.strip_prefix("name = ") {
                    name = Some(value.trim().trim_matches('"'));
                } else if let Some(value) = line.strip_prefix("source = ") {
                    // The key of the table, not a word inside a registry address.
                    local = value.contains("editable =") || value.contains("virtual =");
                }
            }
            if let (Some(name), false) = (name, local) {
                names.insert(normalise(name));
            }
        }
    } else {
        for raw in content.lines() {
            let line = raw.split(" #").next().unwrap_or("").trim();
            let line = line.trim_end_matches('\\').trim_end();
            if line.is_empty() || line.starts_with('#') || line.starts_with("--hash") {
                continue;
            }
            let end = line
                .find(|c: char| !(c.is_ascii_alphanumeric() || "-_.".contains(c)))
                .unwrap_or(line.len());
            let (name, rest) = line.split_at(end);
            let rest = rest.trim_start();
            let follows = rest.is_empty() || rest.starts_with(|c| "=<>~!@;([".contains(c));
            if name.starts_with(|c: char| c.is_ascii_alphanumeric()) && follows {
                names.insert(normalise(name));
            } else {
                skipped.push(line.to_string());
            }
        }
    }
    (names.into_iter().collect(), skipped)
}

fn normalise(name: &str) -> String {
    name.to_ascii_lowercase()
        .split(['-', '_', '.'])
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_profile(packages: &[(&str, u64)]) -> DependencyProfile {
        DependencyProfile::from_counts(packages.iter().map(|(n, c)| (n.to_string(), *c)))
    }

    #[test]
    fn test_profile_from_counts() {
        let profile = make_profile(&[("numpy", 3), ("pandas", 2), ("flask", 1)]);
        assert_eq!(profile.total_packages, 3);
        assert!((profile.distribution["numpy"] - 0.5).abs() < 1e-10);
        assert!((profile.distribution["pandas"] - 1.0 / 3.0).abs() < 1e-10);
    }

    #[test]
    fn test_profile_uniform() {
        let pkgs: Vec<String> = vec!["a".into(), "b".into(), "c".into()];
        let profile = DependencyProfile::uniform(&pkgs);
        assert!((profile.distribution["a"] - 1.0 / 3.0).abs() < 1e-10);
    }

    #[test]
    fn test_kl_identical_distributions() {
        let p = make_profile(&[("a", 1), ("b", 1)]);
        let q = make_profile(&[("a", 1), ("b", 1)]);
        let kl = EvictionStrategy::kl_divergence_smoothed(&p, &q, 1e-10);
        assert!(kl.abs() < 1e-6);
    }

    #[test]
    fn test_kl_different_distributions() {
        let p = make_profile(&[("a", 1)]);
        let q = make_profile(&[("b", 1)]);
        let kl = EvictionStrategy::kl_divergence_smoothed(&p, &q, 1e-10);
        assert!(kl > 0.0);
    }

    #[test]
    fn test_kl_infinite_divergence() {
        let p = make_profile(&[("a", 1)]);
        let q = make_profile(&[("b", 1)]);
        let kl = EvictionStrategy::kl_divergence(&p, &q);
        assert_eq!(kl, f64::MAX);
    }

    #[test]
    fn test_js_divergence_symmetric() {
        let p = make_profile(&[("a", 2), ("b", 1)]);
        let q = make_profile(&[("b", 2), ("c", 1)]);
        let js_pq = EvictionStrategy::js_divergence(&p, &q);
        let js_qp = EvictionStrategy::js_divergence(&q, &p);
        assert!((js_pq - js_qp).abs() < 1e-6);
    }

    #[test]
    fn test_similarity() {
        let p = make_profile(&[("a", 1)]);
        let q = make_profile(&[("a", 1)]);
        let sim = EvictionStrategy::similarity(&p, &q);
        assert!((sim - 1.0).abs() < 1e-6);
    }

    #[test]
    fn test_similarity_different() {
        let p = make_profile(&[("a", 1)]);
        let q = make_profile(&[("b", 1)]);
        let sim = EvictionStrategy::similarity(&p, &q);
        assert!(sim < 1.0);
        assert!(sim > 0.0);
    }

    #[test]
    fn test_eviction_score_isolated_project() {
        let target = ProjectProfile::new(
            "isolated",
            make_profile(&[("obscure-pkg", 1)]),
            10_000_000, // large cache
        );
        let others = vec![
            ProjectProfile::new(
                "common-a",
                make_profile(&[("numpy", 1), ("pandas", 1)]),
                5_000_000,
            ),
            ProjectProfile::new(
                "common-b",
                make_profile(&[("numpy", 1), ("flask", 1)]),
                5_000_000,
            ),
        ];
        let score = EvictionStrategy::eviction_score(&target, &others);
        assert!(score > 1.0, "score was {}", score);
    }

    #[test]
    fn test_eviction_score_common_project() {
        let target = ProjectProfile::new("common", make_profile(&[("numpy", 1)]), 1_000_000);
        let others = vec![ProjectProfile::new(
            "also-common",
            make_profile(&[("numpy", 1)]),
            1_000_000,
        )];
        let score = EvictionStrategy::eviction_score(&target, &others);
        // Should be low since they share numpy
        assert!(score < 1.0);
    }

    #[test]
    fn test_rank_eviction_candidates() {
        let projects = vec![
            ProjectProfile::new(
                "common-a",
                make_profile(&[("numpy", 1), ("pandas", 1)]),
                1_000_000,
            ),
            ProjectProfile::new(
                "common-b",
                make_profile(&[("numpy", 1), ("pandas", 1)]),
                1_000_000,
            ),
            ProjectProfile::new("outlier", make_profile(&[("obscure-xyz", 1)]), 2_000_000),
        ];

        let ranked = EvictionStrategy::rank_eviction_candidates(&projects);
        assert_eq!(ranked.len(), 3);
        // Outlier should be first
        assert_eq!(ranked[0].0.name, "outlier");
    }

    #[test]
    fn test_select_evictions() {
        // With three common projects and one outlier, the outlier should be evicted first.
        let projects = vec![
            ProjectProfile::new(
                "common-a",
                make_profile(&[("numpy", 1), ("pandas", 1)]),
                1_000_000,
            ),
            ProjectProfile::new(
                "common-b",
                make_profile(&[("numpy", 1), ("pandas", 1)]),
                1_000_000,
            ),
            ProjectProfile::new(
                "common-c",
                make_profile(&[("numpy", 1), ("pandas", 1)]),
                1_000_000,
            ),
            ProjectProfile::new("outlier", make_profile(&[("obscure", 1)]), 500_000),
        ];

        let evicted = EvictionStrategy::select_evictions(&projects, 100_000);
        assert!(!evicted.is_empty());
        assert!(
            evicted.contains(&"obscure".to_string()),
            "expected obscure to be evicted first, got: {:?}",
            evicted
        );
    }

    #[test]
    fn test_empty_profiles() {
        let p = DependencyProfile::from_counts(vec![]);
        let q = DependencyProfile::from_counts(vec![]);
        assert!(p.is_empty());
        assert!(q.is_empty());

        let kl = EvictionStrategy::kl_divergence_smoothed(&p, &q, 1e-10);
        assert!(kl.abs() < 1e-6);
    }

    #[test]
    fn test_profile_packages_set() {
        let p = make_profile(&[("a", 1), ("b", 1)]);
        let pkgs = p.packages();
        assert!(pkgs.contains("a"));
        assert!(pkgs.contains("b"));
        assert!(!pkgs.contains("c"));
    }
}
