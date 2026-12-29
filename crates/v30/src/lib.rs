//! The NEC V30 (uPD70116) and V35 (uPD70330).
//!
//! The V30 is an 8086 with the 80186's instructions and NEC's own: bit operations, packed decimal strings, bit fields and
//! `REPC`/`REPNC`. The V35 puts the same processor on a chip with 256 bytes of RAM that hold eight register banks, timers,
//! an interrupt controller and special function registers ([`Cpu::v35`]).
//!
//! Registers have NEC's names; `docs` of [`Cpu`] say which 8086 register each one is.
//!
//! What an instruction does follows the chip: the SingleStepTests V30 suite, recorded from a real one, is the judge
//! (`src/singlestep.rs`). How long it takes is a model, not a bus simulation: the counts of the instruction tables in
//! NEC's "uPD70116 User's Manual" (the best case, by operand and by odd or even address), plus a six-byte prefetch queue
//! that fills in the clocks an instruction leaves over and makes the next one wait when it is short. The interplay is that
//! of MAME's V30, so a program loses the same clocks in both. The recorded bus cycles of the suite are not reproduced.
//!
//! Left out: the V30's 8080 emulation mode (`BRKEM` is an instruction without effect here), and the V35's DMA channels,
//! serial ports, macro service, watchdog and refresh (their registers keep what is written).
#![forbid(unsafe_code)]

mod alu;
mod cpu;
pub mod disassemble;
mod exec;
#[cfg(test)]
mod singlestep;
mod v35;

pub use cpu::{AW, BP, BW, Bus, CW, Cpu, DS0, DS1, DW, IX, IY, PS, SP, SS};
pub use v35::{Interrupt, V35};
