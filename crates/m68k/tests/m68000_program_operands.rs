//! A PC-relative operand is read in program space (PRM 2.2.11, 2.2.12) and through the bus's own access for it.

use m68k::m68000::Cpu;
use m68k::{Bus as M68kBus, BusFault, FunctionCode, Size};

/// Plain reads and operand reads in program space, in order: (address, function code, operand).
#[derive(Default)]
struct Bus {
    program: Vec<u16>,
    reads: Vec<(u32, u8, bool)>,
}

impl Bus {
    fn get(&mut self, addr: u32, size: Size, fc: FunctionCode, operand: bool) -> u32 {
        self.reads.push((addr, fc.0, operand));
        let word = self.program.get(addr as usize / 2).copied().unwrap_or(0);
        match size {
            Size::Byte if addr & 1 == 0 => u32::from(word >> 8),
            Size::Byte => u32::from(word & 0xFF),
            _ => u32::from(word),
        }
    }
}

impl M68kBus for Bus {
    fn read(&mut self, addr: u32, size: Size, fc: FunctionCode) -> Result<u32, BusFault> {
        Ok(self.get(addr, size, fc, false))
    }
    fn read_program_operand(
        &mut self,
        addr: u32,
        size: Size,
        fc: FunctionCode,
    ) -> Result<u32, BusFault> {
        Ok(self.get(addr, size, fc, true))
    }
    fn write(&mut self, _: u32, _: Size, _: u32, _: FunctionCode) -> Result<(), BusFault> {
        Ok(())
    }
}

/// The reads of one instruction at 0 that are not its own words, for supervisor (`true`) or user mode.
fn operand_reads(program: &[u16], supervisor: bool) -> Vec<(u32, u8, bool)> {
    let mut bus = Bus {
        program: program.to_vec(),
        reads: Vec::new(),
    };
    let mut cpu = Cpu::new();
    cpu.set_sr(if supervisor { 0x2700 } else { 0 });
    cpu.a[0] = 0x100;
    cpu.pc = 0;
    cpu.set_prefetch([program[0], program.get(1).copied().unwrap_or(0)]);
    cpu.step(&mut bus);
    bus.reads.retain(|r| r.0 >= 0x100);
    bus.reads
}

#[test]
fn pc_relative_operands_are_program_reads() {
    // MOVE.W $100(PC),D0 and MOVE.L $100(PC),D0: the base is the extension word's address, 2
    let word = [0x303A, 0x00FE];
    assert_eq!(operand_reads(&word, true), [(0x100, 6, true)]);
    assert_eq!(operand_reads(&word, false), [(0x100, 2, true)]);
    let long = [0x203A, 0x00FE];
    assert_eq!(
        operand_reads(&long, true),
        [(0x100, 6, true), (0x102, 6, true)]
    );
    // MOVE.B $7E(PC,A0.L),D0
    assert_eq!(operand_reads(&[0x103B, 0x887E], true), [(0x180, 6, true)]);
    // MOVEM.W $100(PC),D0/D1, with the word it reads too many
    assert_eq!(
        operand_reads(&[0x4CBA, 0x0003, 0x00FC], true),
        [(0x100, 6, true), (0x102, 6, true), (0x104, 6, true)]
    );
}

#[test]
fn other_operands_stay_data_reads() {
    // MOVE.W (A0),D0 and MOVE.W $100.W,D0
    assert_eq!(operand_reads(&[0x3010, 0], true), [(0x100, 5, false)]);
    assert_eq!(operand_reads(&[0x3038, 0x0100], false), [(0x100, 1, false)]);
    // LEA $100(PC),A1 reads nothing
    assert_eq!(operand_reads(&[0x43FA, 0x00FE], true), []);
}
