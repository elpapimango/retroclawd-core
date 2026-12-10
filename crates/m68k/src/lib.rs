//! The Motorola 68k family: 68000, 68008, 68010, 68020, 68030 and 68040 integer units.
//!
//! Two engines behind one `Bus` and one `disassemble`:
//!
//! - [`m68000::Cpu`]: the 68000, exact to the bus cycle, checked against SingleStepTests 68000/v1 (see
//!   `tests/singlestep-expected.md`). Until version 0.1.1 it was the crate `rc-mc68000`, which is no longer developed.
//!   Its clock accounting is a type parameter, `Cpu<T: m68000::Timing>`; `m68000::BusCycles` (every bus cycle, as the chip)
//!   is the default and the only timing built.
//! - [`Cpu`]: every model, instruction-exact.
//!
//! [`Processor`] holds either, for a machine whose model is a setting.
//!
//! [`Cpu`] covers the whole family (`Model`): the 68000 instruction set (the 68008 is the same set on an 8-bit data bus: every
//! word or long access reaches `Bus` as byte accesses, `Cpu::address_mask` is its 22 address lines); from the 68010 `MOVEC`, `MOVES`, `RTD`, `BKPT`,
//! `MOVE from CCR` and the vector base register; from the 68020 the 32-bit address space with unaligned access,
//! the full-format index modes (scaled index, base and outer displacements, memory indirection), bit fields, `CAS`,
//! `CAS2`, `CHK2`/`CMP2`, `PACK`/`UNPK`, `TRAPcc`, `LINK.L`, `EXTB`, 32-bit multiply and divide, `RTM`/`CALLM` (68020
//! only), the master stack pointer and the cache control registers. The 68040 keeps the 68030's integer instructions (except
//! `CALLM`/`RTM`, and `CAAR` is gone) and adds `MOVE16`, `CINV`/`CPUSH`, `PFLUSH`/`PTEST`, the `MOVEC` registers TC, ITT0/1,
//! DTT0/1, URP, SRP and MMUSR, and the format 7 access fault frame. The floating point unit (`rc-m68881`, including the 68040's
//! built-in one) and the memory management units (`rc-pmmu` for the 68030, `rc-mmu040` for the 68040) are coprocessors and
//! translation hooks on `Bus`.
//!
//! What is exact: registers, flags, memory results and exceptions of every instruction (the 68000 mode is checked
//! against the `m68000` module on random programs). What is not modelled: the prefetch queue and cycle timing (`step` returns an estimate
//! of the clocks), the caches (the control registers are stored), the register restore of a refused access before the 68030 (see `Bus::read`) and
//! the exact internal state in the stack frames of address errors (the fields are filled in as far as they are known).
#![forbid(unsafe_code)]

mod bus;
mod cpu;
pub mod disassemble;
mod ea;
mod exec;
mod fields;
pub mod m68000;
mod processor;
mod timing;

pub use bus::{Bus, BusFault, CoprocessorResult, FunctionCode, IackResponse, Size};
pub use cpu::{Cpu, CpuFault, Model, Regs040};
pub use ea::CpOperand;
pub use processor::Processor;
