use std::process::Command;

/// Runs the tool; returns whether it succeeded and what it said.
fn run(args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_cpu-bench"))
        .args(args)
        .output()
        .unwrap();
    let said = [out.stdout, out.stderr].concat();
    (
        out.status.success(),
        String::from_utf8_lossy(&said).into_owned(),
    )
}

#[test]
fn only_that_matches_nothing_is_an_error() {
    let (ok, said) = run(&["--only", "no-such-core"]);
    assert!(!ok && said.contains("no-such-core"), "{said}");
}

#[test]
fn a_missing_baseline_is_named() {
    let (ok, said) = run(&["--compare", "missing-baseline.tsv"]);
    assert!(!ok && said.contains("missing-baseline.tsv"), "{said}");
}

#[cfg(debug_assertions)]
#[test]
fn a_debug_build_does_not_save() {
    let (ok, said) = run(&["--save", "never-written.tsv"]);
    assert!(!ok && said.contains("release"), "{said}");
    assert!(!std::path::Path::new("never-written.tsv").exists());
}

#[test]
fn a_row_is_measured_and_shown() {
    let (ok, said) = run(&["--quick", "--only", "z80//alu"]);
    assert!(ok && said.contains("z80") && said.contains("alu"), "{said}");
}

#[test]
fn a_quick_run_is_not_saved() {
    let (ok, said) = run(&["--quick", "--save", "never-quick.tsv"]);
    assert!(!ok && said.contains("--quick"), "{said}");
    assert!(!std::path::Path::new("never-quick.tsv").exists());
}
