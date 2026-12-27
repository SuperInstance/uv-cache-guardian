use assert_cmd::Command;
use std::fs;
use uv_cache_guardian::cli::parse_size;
use uv_cache_guardian::eviction::*;
use uv_cache_guardian::monitor::CacheGuardian;

fn bin() -> Command {
    Command::cargo_bin("uv-cache-guardian").unwrap()
}

fn out(args: &[&str]) -> (bool, String) {
    let o = bin().args(args).output().unwrap();
    let text =
        String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr);
    (o.status.success(), text)
}

#[test]
fn a_missing_cache_is_an_error_not_an_empty_cache() {
    assert!(CacheGuardian::new("/no/such/cache").measure().is_err());
}

#[test]
fn bandwidth_and_time_are_not_reported_as_satisfied() {
    let d = tempfile::tempdir().unwrap();
    let (ok, text) = out(&["--cache-path", d.path().to_str().unwrap(), "status"]);
    assert!(ok, "{text}");
    assert!(
        !text.contains("✓ Bandwidth") && !text.contains("✓ Time"),
        "{text}"
    );
    assert!(text.contains("not measured"), "{text}");
}

#[test]
fn check_fails_when_over_the_disk_budget() {
    let d = tempfile::tempdir().unwrap();
    fs::write(d.path().join("f"), vec![0u8; 100]).unwrap();
    let (ok, _) = out(&[
        "--cache-path",
        d.path().to_str().unwrap(),
        "--max-disk",
        "10B",
        "check",
    ]);
    assert!(!ok);
}

#[test]
fn status_writes_the_output_file_given_after_the_command() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("s.json");
    let (ok, text) = out(&[
        "--cache-path",
        d.path().to_str().unwrap(),
        "status",
        "--format",
        "json",
        "--output",
        file.to_str().unwrap(),
    ]);
    assert!(ok, "{text}");
    assert!(fs::read_to_string(file).unwrap().contains("\"stats\""));
}

#[test]
fn lock_files_give_package_names() {
    let d = tempfile::tempdir().unwrap();
    let lock = d.path().join("uv.lock");
    fs::write(&lock, "version = 1\n\n[[package]]\nname = \"app\"\nversion = \"0.1.0\"\nsource = { editable = \".\" }\ndependencies = [\n    { name = \"numpy\" },\n]\n\n[[package]]\nname = \"numpy\"\nversion = \"2.0.0\"\nsource = { registry = \"https://pypi.org/simple\" }\n").unwrap();
    let (ok, text) = out(&[
        "--cache-path",
        d.path().to_str().unwrap(),
        "evict",
        "--projects",
        lock.to_str().unwrap(),
    ]);
    assert!(ok, "{text}");
    assert!(text.contains("numpy"), "{text}");
    for junk in ["name", "source", "{", " app\n"] {
        assert!(
            !text
                .lines()
                .any(|l| l.trim_start().starts_with(char::is_numeric) && l.contains(junk)),
            "{text}"
        );
    }
}

#[test]
fn shared_packages_are_not_evicted() {
    let p = |n: &str, pkgs: &[&str]| {
        ProjectProfile::new(
            n,
            DependencyProfile::from_counts(pkgs.iter().map(|s| (s.to_string(), 1))),
            1000,
        )
    };
    let got = EvictionStrategy::select_evictions(
        &[p("a", &["numpy", "x"]), p("b", &["numpy", "y"])],
        u64::MAX,
    );
    assert!(!got.contains(&"numpy".to_string()), "{got:?}");
}

#[test]
fn history_without_a_header_keeps_its_first_row() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("h.csv");
    fs::write(&f, "PR-1,\"numpy\",10,1\nPR-2,\"numpy\",10,1\n").unwrap();
    let (ok, text) = out(&["analyze", "--history", f.to_str().unwrap()]);
    assert!(ok && text.contains("Records analyzed: 2"), "{text}");
    assert!(!text.contains("Estimated savings"), "{text}");
    fs::write(&f, "PR-1,numpy,ten,1\n").unwrap();
    assert!(!out(&["analyze", "--history", f.to_str().unwrap()]).0);
}

#[test]
fn impossible_sizes_are_errors() {
    for s in ["-1GB", "nan", "inf", "1e30GB"] {
        assert!(parse_size(s).is_err(), "{s}");
    }
}

#[test]
fn a_registry_address_does_not_make_a_package_local() {
    let lock = "[[package]]\nname = \"six\"\nsource = { registry = \"https://virtual.example/editable\" }\n";
    assert_eq!(parse_packages(lock, true).0, vec!["six"]);
}

#[test]
fn huge_counts_and_windows_do_not_panic() {
    let p = DependencyProfile::from_counts([("a".to_string(), u64::MAX), ("b".to_string(), 1)]);
    assert!(p.distribution["a"] > 0.9);
    let mut history = uv_cache_guardian::ci::PrHistory::new();
    history.add(uv_cache_guardian::ci::PrRecord {
        pr_id: "1".into(),
        timestamp: chrono::Utc::now(),
        packages_downloaded: vec!["a".into()],
        total_bytes: 1,
        duration_seconds: 1,
        cache_warmed: false,
    });
    for hours in [i64::MAX, i64::MIN, 1_000_000_000_000] {
        history.potential_savings(hours);
        history.warming_suggestions(hours);
    }
}
