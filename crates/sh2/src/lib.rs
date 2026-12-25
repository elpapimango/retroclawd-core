//! The Hitachi SH-2 as the SH7604 (sold as SH7095): a 32-bit big-endian RISC processor with 16-bit instructions, a five-stage
//! pipeline and delayed branches, together with the modules on its die: a 4 KB cache, the interrupt controller, two DMA
//! channels, the division unit, the free-running timer and the watchdog timer.
//!
//! The core counts time in its own clock (`Cpu::t`) and asks the machine, through [`Bus`], what an access to external memory
//! gives and when it is over. Waits, bus sharing and memory maps are the machine's business; the cache, the write buffer and
//! the pipeline's stalls are counted here.
//!
//! Sources: "SH7604 Hardware Manual" (Hitachi, rev. 4.0) and "SH7000/SH7600 Series Programming Manual" (Hitachi, 1994).
//! Section and table numbers in the comments are theirs. What is simplified or left out:
//! - the user break controller, the refresh timer, the standby modes and the NMI pin only keep their registers;
//! - the serial interface keeps its registers and reports an empty transmitter; no data moves;
//! - a delayed branch and the instruction in its slot are one [`Cpu::step`].
#![forbid(unsafe_code)]

mod cache;
mod cpu;
pub mod disassemble;
mod exec;
mod onchip;

pub use cpu::{Bus, Cpu, Size};
