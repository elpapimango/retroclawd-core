//! `cargo run --release -p cpu-bench -- [--only TEXT] [--quick] [--save [FILE]] [--compare [FILE]]`

use cpu_bench::baseline::{self, Rows};
use cpu_bench::{Case, Sample};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::time::Duration;

const BASELINE: &str = "target/cpu-bench/baseline.tsv";
const USAGE: &str = "usage: cpu-bench [--only TEXT] [--quick] [--save [FILE]] [--compare [FILE]]
  --only TEXT       run the rows whose core/variant/program holds TEXT
  --quick           one process instead of fifteen (rough numbers)
  --save [FILE]     keep the results (default target/cpu-bench/baseline.tsv); with --only, the other rows stay
  --compare [FILE]  show the change against a saved run";

#[derive(Default)]
struct Options {
    only: Option<String>,
    quick: bool,
    save: Option<PathBuf>,
    compare: Option<PathBuf>,
    /// Used by the tool on itself: measure each row once and print the numbers for the parent.
    round: bool,
}

fn options(args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut args = args.peekable();
    let mut o = Options::default();
    while let Some(arg) = args.next() {
        let mut file = || {
            let named = args.next_if(|a| !a.starts_with("--"));
            PathBuf::from(named.unwrap_or_else(|| BASELINE.into()))
        };
        match arg.as_str() {
            "--quick" => o.quick = true,
            "--round" => o.round = true,
            "--save" => o.save = Some(file()),
            "--compare" => o.compare = Some(file()),
            "--only" => o.only = Some(args.next().ok_or("--only needs a text")?),
            _ => return Err(format!("unknown argument {arg:?}\n{USAGE}")),
        }
    }
    Ok(o)
}

type Key = (String, String, String);

fn key(case: &Case) -> Key {
    (
        case.core.to_string(),
        case.variant.to_string(),
        case.program.to_string(),
    )
}

/// One process's turn: every row once, a line each: `core variant program mips times-real`, tab-separated.
fn round(cases: &[Case]) -> Result<(), String> {
    for case in cases {
        let n = cpu_bench::calibrate(case, Duration::from_millis(20));
        let s = cpu_bench::measure(case, n, 2)?;
        let real = s.times_real.map_or_else(|| "-".into(), |x| x.to_string());
        println!(
            "{}\t{}\t{}\t{}\t{real}",
            case.core, case.variant, case.program, s.mips
        );
    }
    Ok(())
}

/// `rounds` fresh processes of this program, and what each measured for each row.
fn processes(o: &Options, rounds: usize) -> Result<BTreeMap<Key, Vec<Sample>>, String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut runs: BTreeMap<Key, Vec<Sample>> = BTreeMap::new();
    for i in 1..=rounds {
        eprint!("\rround {i}/{rounds}");
        let mut child = Command::new(&me);
        child.arg("--round");
        if let Some(only) = &o.only {
            child.args(["--only", only]);
        }
        let out = child.output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            eprintln!();
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
        }
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let bad = || format!("unreadable line from a round: {line:?}");
            let [core, variant, program, mips, real] = line.split('\t').collect::<Vec<_>>()[..]
            else {
                return Err(bad());
            };
            let mips: f64 = mips.parse().map_err(|_| bad())?;
            runs.entry((core.into(), variant.into(), program.into()))
                .or_default()
                .push(Sample {
                    mips,
                    ns: 1000.0 / mips,
                    times_real: real.parse().ok(),
                    spread_percent: 0.0,
                });
        }
    }
    eprintln!();
    Ok(runs)
}

fn run() -> Result<(), String> {
    let o = options(std::env::args().skip(1))?;
    if o.quick && o.save.is_some() {
        return Err("not saving the rough numbers of --quick".into());
    }
    if cfg!(debug_assertions) && !o.round {
        if o.save.is_some() {
            return Err("not saving the numbers of a debug build: use --release".into());
        }
        eprintln!("warning: a debug build, these numbers mean nothing: use --release");
    }
    let mut cases = cpu_bench::cases();
    if let Some(only) = &o.only {
        cases.retain(|c| c.name().contains(only.as_str()));
        if cases.is_empty() {
            return Err(format!("no row matches {only:?} (core/variant/program)"));
        }
    }
    if o.round {
        return round(&cases);
    }
    // read both files before measuring, so a bad one is reported at once
    let before = o.compare.as_deref().map(baseline::load).transpose()?;
    let mut saved = match &o.save {
        Some(path) if o.only.is_some() && path.exists() => baseline::load(path)?,
        _ => Rows::new(),
    };

    let runs = processes(&o, if o.quick { 1 } else { 15 })?;
    println!(
        "{:<8} {:<13} {:<7} {:>8} {:>9} {:>8} {:>8}{}",
        "core",
        "variant",
        "program",
        "MIPS",
        "ns/instr",
        "x real",
        "spread",
        if before.is_some() { "   change" } else { "" }
    );
    for case in cases {
        let key = key(&case);
        let s = runs
            .get(&key)
            .map(|r| cpu_bench::fastest_of(r))
            .ok_or_else(|| format!("{}: not measured", case.name()))?;
        let real = s
            .times_real
            .map_or_else(|| "-".into(), |x| format!("{x:.1}"));
        let change = before.as_ref().map_or_else(String::new, |rows| {
            rows.get(&key).map_or_else(
                || "      new".into(),
                |&old| format!(" {:>+7.1}%", baseline::change_percent(old, s.mips)),
            )
        });
        println!(
            "{:<8} {:<13} {:<7} {:>8.1} {:>9.2} {:>8} {:>7.1}%{change}",
            case.core, case.variant, case.program, s.mips, s.ns, real, s.spread_percent
        );
        saved.insert(key, s.mips);
    }
    if let Some(path) = &o.save {
        baseline::save(path, &saved).map_err(|e| format!("{}: {e}", path.display()))?;
        println!("saved to {}", path.display());
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
