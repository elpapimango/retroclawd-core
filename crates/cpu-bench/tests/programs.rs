//! Every benchmark program runs on its core and shows that it did: a runaway program must not report a speed.

use cpu_bench::{PROGRAMS, Probe, cases, check};
use std::collections::{BTreeMap, BTreeSet};

#[test]
fn every_case_runs_its_program() {
    for case in cases() {
        let mut s = (case.make)();
        s.run(200_000);
        check(&case, &s.probe()).unwrap();
    }
}

#[test]
fn every_core_has_all_five_programs() {
    let mut found: BTreeMap<(&str, &str), BTreeSet<&str>> = BTreeMap::new();
    for case in cases() {
        found
            .entry((case.core, case.variant))
            .or_default()
            .insert(case.program);
    }
    assert!(!found.is_empty());
    for (core, programs) in found {
        assert_eq!(programs, PROGRAMS.into_iter().collect(), "{core:?}");
    }
}

#[test]
fn a_program_that_has_left_its_code_fails_the_check() {
    let case = &cases()[0];
    let good = Probe {
        pc: case.code.start,
        passes: 1,
        result: case.expected,
    };
    assert!(check(case, &good).is_ok());
    for bad in [
        Probe {
            pc: case.code.end,
            ..good
        },
        Probe { passes: 0, ..good },
        Probe {
            result: case.expected ^ 1,
            ..good
        },
    ] {
        let message = check(case, &bad).unwrap_err();
        assert!(
            message.contains(case.core) && message.contains(case.program),
            "{message}"
        );
    }
}

#[test]
fn every_core_is_measured() {
    let cores: BTreeSet<&str> = cases().iter().map(|c| c.core).collect();
    assert_eq!(
        cores,
        BTreeSet::from([
            "gsu", "huc6280", "m68k", "mc68000", "mos6502", "sh2", "sm83", "spc700", "v30",
            "w65c816", "z80"
        ])
    );
}

/// The two 68k cores must do the same work on the same bytes, or their rows do not compare.
#[test]
fn the_68000_rows_run_identical_code() {
    let all = cases();
    for program in PROGRAMS {
        let probe = |core: &str, variant: &str| {
            let case = all
                .iter()
                .find(|c| c.core == core && c.variant == variant && c.program == program)
                .unwrap_or_else(|| panic!("no case {core}/{variant}/{program}"));
            let mut s = (case.make)();
            s.run(200_000);
            s.probe()
        };
        assert_eq!(probe("mc68000", ""), probe("m68k", "68000"), "{program}");
    }
}
