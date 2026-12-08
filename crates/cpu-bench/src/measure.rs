//! Timing a case: a warm-up run, then several timed runs; the middle one is reported.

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

/// Times `repeats` runs of `instructions` each.
///
/// # Errors
/// The program did not pass its check afterwards: no speed is reported for it.
pub fn measure(case: &Case, instructions: u64, repeats: usize) -> Result<Sample, String> {
    let mut subject = (case.make)();
    black_box(subject.run(instructions));
    let mut seconds = Vec::with_capacity(repeats);
    let mut clocks = 0u64;
    for _ in 0..repeats.max(1) {
        let start = Instant::now();
        clocks += black_box(subject.run(black_box(instructions)));
        seconds.push(start.elapsed().as_secs_f64());
    }
    check(case, &black_box(subject.probe()))?;
    let runs = seconds.len() as f64;
    let (median, spread_percent) = median_and_spread(&mut seconds);
    Ok(Sample {
        mips: instructions as f64 / median / 1e6,
        ns: median * 1e9 / instructions as f64,
        times_real: case
            .clock_hz
            .map(|hz| clocks as f64 / runs / median / hz as f64),
        spread_percent,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_median_and_the_spread_of_three_runs() {
        let (median, spread) = median_and_spread(&mut [4.0, 2.0, 3.0]);
        assert_eq!(median, 3.0);
        assert!((spread - 66.666).abs() < 0.01, "{spread}");
    }
}
