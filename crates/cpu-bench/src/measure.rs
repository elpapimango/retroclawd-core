//! Timing a case: a warm-up run, then timed runs; the fastest is reported. On the host a program can run at half speed from
//! one process to the next (what the branch and cache predictors make of it), and everything else that disturbs a run only
//! slows it, so the command line measures each row in several fresh processes and keeps the fastest.

use crate::{Case, check};
use std::hint::black_box;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug)]
pub struct Sample {
    /// Million instructions per second.
    pub mips: f64,
    /// Host nanoseconds per instruction.
    pub ns: f64,
    /// Emulated clocks per second over the real chip's clock.
    pub times_real: Option<f64>,
    /// Fastest to slowest run, in percent of the median.
    pub spread_percent: f64,
}

/// The median of `values` and the spread `(max - min) / median` in percent. Sorts them.
#[must_use]
pub fn median_and_spread(values: &mut [f64]) -> (f64, f64) {
    values.sort_by(f64::total_cmp);
    let mid = values.len() / 2;
    let median = if values.len() % 2 == 1 {
        values[mid]
    } else {
        (values[mid - 1] + values[mid]) / 2.0
    };
    (
        median,
        (values[values.len() - 1] - values[0]) / median * 100.0,
    )
}

/// The number of instructions that takes about `target` on this machine.
#[must_use]
pub fn calibrate(case: &Case, target: Duration) -> u64 {
    let mut subject = (case.make)();
    let mut n = 100_000u64;
    loop {
        let start = Instant::now();
        black_box(subject.run(n));
        let took = start.elapsed();
        if took >= target / 10 {
            return (n as f64 * target.as_secs_f64() / took.as_secs_f64()) as u64;
        }
        n *= 4;
    }
}

/// The fastest of several runs of one row, with the spread of all of them.
///
/// # Panics
/// `samples` is empty.
#[must_use]
pub fn fastest_of(samples: &[Sample]) -> Sample {
    let mut mips: Vec<f64> = samples.iter().map(|s| s.mips).collect();
    let (_, spread_percent) = median_and_spread(&mut mips);
    let best = samples
        .iter()
        .max_by(|a, b| a.mips.total_cmp(&b.mips))
        .expect("at least one run");
    Sample {
        spread_percent,
        ..*best
    }
}

/// Times `repeats` runs of `instructions` each.
///
/// # Errors
/// The program did not pass its check afterwards: no speed is reported for it.
pub fn measure(case: &Case, instructions: u64, repeats: usize) -> Result<Sample, String> {
    let mut subject = (case.make)();
    black_box(subject.run(instructions));
    let warm = subject.probe().passes;
    let mut seconds = Vec::with_capacity(repeats);
    let mut clocks = 0u64;
    for _ in 0..repeats.max(1) {
        let start = Instant::now();
        clocks += black_box(subject.run(black_box(instructions)));
        seconds.push(start.elapsed().as_secs_f64());
    }
    let probe = black_box(subject.probe());
    check(case, &probe)?;
    // count, result and PC all stay right in a CPU that halted or got stuck after some good passes
    if probe.passes == warm {
        return Err(format!(
            "{}: no further pass finished while it was timed",
            case.name()
        ));
    }
    let runs = seconds.len() as f64;
    let (_, spread_percent) = median_and_spread(&mut seconds);
    // sorted: the first is the fastest
    let fastest = seconds[0];
    Ok(Sample {
        mips: instructions as f64 / fastest / 1e6,
        ns: fastest * 1e9 / instructions as f64,
        times_real: case
            .clock_hz
            .map(|hz| clocks as f64 / runs / fastest / hz as f64),
        spread_percent,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A program that made some good passes and then stopped: PC, count and result all still look right.
    struct Halted;

    impl crate::Subject for Halted {
        fn run(&mut self, _n: u64) -> u64 {
            0
        }

        fn probe(&self) -> crate::Probe {
            crate::Probe {
                pc: 0,
                passes: 3,
                result: 7,
            }
        }
    }

    #[test]
    fn a_program_that_stops_making_passes_gets_no_speed() {
        let case = Case {
            core: "stub",
            variant: "",
            program: "halt",
            clock_hz: None,
            code: 0..1,
            expected: 7,
            make: || Box::new(Halted),
        };
        let error = measure(&case, 1000, 2).unwrap_err();
        assert!(error.contains("stub//halt"), "{error}");
    }

    #[test]
    fn the_fastest_run_is_reported_with_the_whole_spread() {
        let run = |mips: f64| Sample {
            mips,
            ns: 1000.0 / mips,
            times_real: Some(mips / 10.0),
            spread_percent: 0.0,
        };
        let s = fastest_of(&[run(80.0), run(180.0), run(85.0)]);
        assert_eq!((s.mips, s.times_real), (180.0, Some(18.0)));
        assert!((s.spread_percent - 100.0 / 85.0 * 100.0).abs() < 0.01);
    }

    #[test]
    fn the_median_and_the_spread_of_three_runs() {
        let (median, spread) = median_and_spread(&mut [4.0, 2.0, 3.0]);
        assert_eq!(median, 3.0);
        assert!((spread - 66.666).abs() < 0.01, "{spread}");
    }
}
