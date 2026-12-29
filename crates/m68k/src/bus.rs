//! What a core needs from the machine around it: one trait for both engines.
//!
//! The 68000 engine (`m68000`) puts on this bus exactly the cycles a real 68000 puts on its 16-bit data bus (UM 5.1): every
//! access is one byte or one word cycle, a long operand is two word cycles, and it never asks for `Size::Long`. A machine
//! sees count, size, function code and address of each, and the instruction's exact total of clocks; the order of the
//! cycles and the position of the internal clocks between them equal SingleStepTests' transaction lists in every case the
//! suite is exact for (`tests/m68000_singlestep.rs` compares them), so a machine may rely on per-cycle timing.
//!
//! The 68010 to 68040 engine (`Cpu`) asks for aligned accesses (it splits an unaligned one on the 68020 and 68030), long
//! ones on the 32-bit models. Each access carries the function code (UM 5.1.2, Table 5-1) so a machine can tell user from
//! supervisor and program from data, and answer the interrupt-acknowledge cycle. The methods with a default are for that
//! engine only, except `iack`, `sync` and `reset_devices`.

use serde::{Deserialize, Serialize};

use crate::cpu::{Cpu, Regs040};

/// Width of one bus cycle, and of an operand. `Byte` drives one data strobe (UDS for an even address, LDS for an odd one).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    Byte,
    Word,
    Long,
}

impl Size {
    pub fn bytes(self) -> u32 {
        match self {
            Size::Byte => 1,
            Size::Word => 2,
            Size::Long => 4,
        }
    }
    pub fn mask(self) -> u32 {
        match self {
            Size::Byte => 0xFF,
            Size::Word => 0xFFFF,
            Size::Long => 0xFFFF_FFFF,
        }
    }
    pub fn msb(self) -> u32 {
        match self {
            Size::Byte => 0x80,
            Size::Word => 0x8000,
            Size::Long => 0x8000_0000,
        }
    }
}

/// The FC2-FC0 lines of a bus cycle (UM Table 5-1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FunctionCode(pub u8);

impl FunctionCode {
    pub const USER_DATA: Self = Self(1);
    pub const USER_PROGRAM: Self = Self(2);
    pub const SUPERVISOR_DATA: Self = Self(5);
    pub const SUPERVISOR_PROGRAM: Self = Self(6);
    /// Interrupt acknowledge (UM 5.1.2).
    pub const CPU_SPACE: Self = Self(7);

    pub fn is_supervisor(self) -> bool {
        self.0 & 4 != 0
    }
}

/// The cycle ended with a bus error (UM 6.3.9.1): from `read`/`write` (BERR) or from `translate`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BusFault;

/// How an interrupt-acknowledge cycle ended (UM 6.3.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IackResponse {
    /// The device put a vector number on the data bus.
    Vector(u8),
    /// VPA was asserted: the core uses the autovector for the level (vector 24 + level).
    Autovector,
    /// BERR was asserted: the spurious interrupt vector (24).
    Spurious,
}

/// What a coprocessor did with a line F instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoprocessorResult {
    /// The instruction was executed (it consumed its own extension words through `Cpu::fetch16`).
    Done,
    /// No coprocessor answers: the line F exception (vector 11).
    NotPresent,
    /// An exception to take (a coprocessor protocol violation, a privilege violation ...): the vector.
    Exception(u8),
}

/// The bus a core drives.
pub trait Bus {
    /// One read cycle; a word or long is big-endian, a byte comes back in the low 8 bits. An `Err` is a bus error. The
    /// 68020+ engine restores no registers for one before the 68030.
    fn read(&mut self, addr: u32, size: Size, fc: FunctionCode) -> Result<u32, BusFault>;
    /// 68000 engine only. A read cycle for an operand addressed relative to the PC: like an instruction fetch it is in
    /// program space (`fc` 2 or 6), but what is read is data. A machine that treats fetches differently from operands
    /// overrides it; the default is a plain `read`.
    fn read_program_operand(
        &mut self,
        addr: u32,
        size: Size,
        fc: FunctionCode,
    ) -> Result<u32, BusFault> {
        self.read(addr, size, fc)
    }
    /// One write cycle; a byte write uses the low 8 bits of `value`.
    fn write(
        &mut self,
        addr: u32,
        size: Size,
        value: u32,
        fc: FunctionCode,
    ) -> Result<(), BusFault>;
    /// The interrupt-acknowledge cycle for `level` (1-7).
    fn iack(&mut self, _level: u8) -> IackResponse {
        IackResponse::Autovector
    }
    /// 68000 engine only. Internal (non-bus) CPU clocks since the previous call; each bus access itself takes the clocks the
    /// engine's `Timing` gives it (4 with `BusCycles`, the default) and is not included. Called before every access and at the end of every instruction. A machine that only needs the
    /// instruction's total (returned by `step`) leaves it empty.
    fn sync(&mut self, _internal_clocks: u32) {}
    /// The RESET instruction asserted the RESET line (UM 6.3.1): reset the external devices.
    fn reset_devices(&mut self) {}
    /// The clocks one access takes, asked only with `Cpu::timing` on: the logical address (masked), its size, whether it is a
    /// write, and the clocks the instruction has taken so far (so a machine can tell where its video beam is).
    fn access_clocks(&mut self, _addr: u32, _size: Size, _write: bool, _elapsed: u32) -> u32 {
        4
    }
    /// A breakpoint acknowledge cycle (`BKPT #n`): the machine may answer with an opcode to execute instead.
    fn breakpoint(&mut self, _number: u8) -> Option<u16> {
        None
    }
    /// A coprocessor instruction (line F with a coprocessor id other than 0 or 1 for the integer unit's own traps).
    /// `opcode` is the line F word, already fetched; `id` its coprocessor id (bits 11-9).
    fn coprocessor(&mut self, _cpu: &mut Cpu, _id: u8, _opcode: u16) -> CoprocessorResult {
        CoprocessorResult::NotPresent
    }
    /// Address translation (the 68030's on-chip PMMU lives in the machine, see the `rc-pmmu` crate): called for every
    /// access with the logical address, the function code and whether it is a write; `read`/`write` then get the
    /// physical address. An `Err` is a bus error (vector 2); the core restores the registers to their values at the
    /// start of the instruction and stacks a format B frame whose PC is the instruction, so `RTE` restarts it.
    /// The default is no translation.
    fn translate(&mut self, addr: u32, _fc: FunctionCode, _write: bool) -> Result<u32, BusFault> {
        Ok(addr)
    }
    /// The 68040's `PFLUSH` and `PTEST` (`op` is the instruction word; the address register is `cpu.a[op & 7]`, the
    /// function code `cpu.dfc`). `PTEST` leaves its result in `cpu.regs040.mmusr`. Called after the privilege check.
    fn mmu_op040(&mut self, _cpu: &mut Cpu, _op: u16) {}
    /// A `MOVEC` wrote one of the 68040's MMU registers (TC, ITT0/1, DTT0/1, URP, SRP, MMUSR): the new set.
    fn mmu_regs040(&mut self, _regs: &Regs040) {}
}
