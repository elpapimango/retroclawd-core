//! Clock accounting of the 68000 engine.
//!
//! The engine asks three questions, and only these: how many clocks a read cycle takes, a write cycle, and an interval
//! with no bus cycle (the internal clocks of an instruction, given in bus-exact clocks). [`BusCycles`] answers as the
//! chip does and is the only timing built today; a cheaper level for a machine that does not need every cycle would be
//! another type here, with no change to the instructions. What does not change with the timing: which bus cycles happen,
//! in which order, with which addresses and function codes.

use crate::Size;

/// The clock cost of what the 68000 engine does.
pub trait Timing: Copy + Default + std::fmt::Debug + PartialEq + Eq + 'static {
    /// Clocks of one read cycle.
    fn read(self, size: Size, instruction: bool) -> u32;
    /// Clocks of one write cycle.
    fn write(self, size: Size) -> u32;
    /// Clocks charged for an interval of `n` bus-exact clocks without a bus cycle.
    fn idle(self, n: u32) -> u32;
}

/// Every bus cycle takes the four clocks of the real chip (UM Table 8-14 and the SingleStepTests cycle counts).
/// The default `Timing` of `Cpu<T>`; a `Timing` that charges less than the chip (a fast mode) must still return the
/// same register and memory results, only its clock counts differ, and `Cpu::new` exists for `BusCycles` alone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BusCycles;

impl Timing for BusCycles {
    #[inline(always)]
    fn read(self, _size: Size, _instruction: bool) -> u32 {
        4
    }

    #[inline(always)]
    fn write(self, _size: Size) -> u32 {
        4
    }

    #[inline(always)]
    fn idle(self, n: u32) -> u32 {
        n
    }
}
