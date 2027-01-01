//! Speed measurements of the CPU cores. Each core runs the same five kinds of program over flat RAM through its public
//! `step`; each program counts its passes and leaves a result, so one that has run off cannot report a speed.

use std::ops::Range;

pub mod baseline;
pub mod cores;
mod measure;

pub use measure::{Sample, calibrate, fastest_of, measure, median_and_spread};

/// The programs every core has.
pub const PROGRAMS: [&str; 5] = ["alu", "memory", "branch", "call", "mixed"];

/// What a program shows about itself after running.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Probe {
    pub pc: u32,
    pub passes: u32,
    pub result: u32,
}

/// A core with a program loaded.
pub trait Subject {
    /// Runs `n` instructions; returns the emulated clocks they took (0 for a core that does not count them).
    fn run(&mut self, n: u64) -> u64;
    fn probe(&self) -> Probe;
}

/// One row of the table.
pub struct Case {
    pub core: &'static str,
    /// Empty when a core has one setting only.
    pub variant: &'static str,
    pub program: &'static str,
    /// The real chip's clock; `None` where there is no times-real-chip figure.
    pub clock_hz: Option<u64>,
    /// Where the PC may be.
    pub code: Range<u32>,
    /// The result each pass leaves.
    pub expected: u32,
    pub make: fn() -> Box<dyn Subject>,
}

impl Case {
    /// `core/variant/program`.
    #[must_use]
    pub fn name(&self) -> String {
        format!("{}/{}/{}", self.core, self.variant, self.program)
    }
}

#[must_use]
pub fn cases() -> Vec<Case> {
    [
        cores::z80::cases(),
        cores::mos6502::cases(),
        cores::huc6280::cases(),
        cores::sm83::cases(),
        cores::spc700::cases(),
        cores::w65c816::cases(),
        cores::m68000::cases(),
        cores::gsu::cases(),
        cores::sh2::cases(),
        cores::v30::cases(),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Whether the program is still where it should be and doing what it should.
///
/// # Errors
/// Names the case and what was wrong.
pub fn check(case: &Case, probe: &Probe) -> Result<(), String> {
    let name = case.name();
    if !case.code.contains(&probe.pc) {
        return Err(format!(
            "{name}: PC ${:X} has left the program (${:X}-${:X})",
            probe.pc, case.code.start, case.code.end
        ));
    }
    if probe.passes == 0 {
        return Err(format!("{name}: no pass of the program finished"));
    }
    if probe.result != case.expected {
        return Err(format!(
            "{name}: result ${:X}, expected ${:X}",
            probe.result, case.expected
        ));
    }
    Ok(())
}
