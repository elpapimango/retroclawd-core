//! One bus trait drives both engines.

use m68k::{Bus, BusFault, Cpu, FunctionCode, Model, Size, m68000};

const PROGRAM: u32 = 0x1000;
const HANDLER: u32 = 0x2000;
const REFUSED: u32 = 0x10_0000;

struct Ram {
    mem: Vec<u8>,
    /// Panic when asked for a long access.
    sixteen_bit: bool,
}

impl Ram {
    /// Reset vectors (stack `$8000`, program `$1000`), the bus error vector and `words` at the program address.
    fn with(words: &[u16]) -> Self {
        let mut ram = Ram {
            mem: vec![0; 0x1_0000],
            sixteen_bit: false,
        };
        for (at, value) in [(0, 0x8000u32), (4, PROGRAM), (8, HANDLER)] {
            ram.mem[at..at + 4].copy_from_slice(&value.to_be_bytes());
        }
        for (i, w) in words.iter().enumerate() {
            let at = PROGRAM as usize + 2 * i;
            ram.mem[at..at + 2].copy_from_slice(&w.to_be_bytes());
        }
        ram
    }

    fn check(&self, addr: u32, size: Size) -> Result<std::ops::Range<usize>, BusFault> {
        assert!(!(self.sixteen_bit && size == Size::Long), "long access");
        if addr >= REFUSED {
            return Err(BusFault);
        }
        Ok(addr as usize..addr as usize + size.bytes() as usize)
    }
}

impl Bus for Ram {
    fn read(&mut self, addr: u32, size: Size, _fc: FunctionCode) -> Result<u32, BusFault> {
        let at = self.check(addr, size)?;
        Ok(self.mem[at].iter().fold(0, |v, &b| v << 8 | u32::from(b)))
    }

    fn write(
        &mut self,
        addr: u32,
        size: Size,
        value: u32,
        _fc: FunctionCode,
    ) -> Result<(), BusFault> {
        let at = self.check(addr, size)?;
        let n = at.len();
        self.mem[at].copy_from_slice(&value.to_be_bytes()[4 - n..]);
        Ok(())
    }
}

#[test]
fn one_bus_type_drives_both_engines() {
    // moveq #5,d0 ; addq.l #1,d0
    let mut ram = Ram::with(&[0x7005, 0x5280]);
    let mut old = m68000::Cpu::new();
    old.reset(&mut ram);
    old.step(&mut ram);
    old.step(&mut ram);
    assert_eq!(old.d[0], 6);
    let mut new = Cpu::new(Model::M68020);
    new.reset(&mut ram);
    new.step(&mut ram);
    new.step(&mut ram);
    assert_eq!(new.d[0], 6);
}

#[test]
fn the_68000_engine_never_asks_for_a_long() {
    // lea $3000.w,a0 ; lea $4000.w,a1 ; move.l (a0),(a1) ; movem.l d0-d1,(a0) ; movem.l (a0),d2-d3
    let mut ram = Ram::with(&[
        0x41F8, 0x3000, 0x43F8, 0x4000, 0x2290, 0x48D0, 0x0003, 0x4CD0, 0x000C,
    ]);
    ram.sixteen_bit = true;
    let mut cpu = m68000::Cpu::new();
    cpu.reset(&mut ram);
    for _ in 0..5 {
        cpu.step(&mut ram);
    }
    assert_eq!(cpu.pc, PROGRAM + 18, "all five instructions ran");
}

#[test]
fn a_refused_access_is_a_bus_error_on_the_68020() {
    // move.w $100000.l,d0 and move.w d0,$100000.l
    for program in [[0x3039, 0x0010, 0x0000], [0x33C0, 0x0010, 0x0000]] {
        let mut ram = Ram::with(&program);
        let mut cpu = Cpu::new(Model::M68020);
        cpu.reset(&mut ram);
        cpu.step(&mut ram);
        assert_eq!(cpu.pc, HANDLER, "{:04x}", program[0]);
        assert!(!cpu.halted);
    }
}

fn word_at(ram: &Ram, at: u32) -> u16 {
    u16::from_be_bytes([ram.mem[at as usize], ram.mem[at as usize + 1]])
}

fn long_at(ram: &Ram, at: u32) -> u32 {
    u32::from(word_at(ram, at)) << 16 | u32::from(word_at(ram, at + 2))
}

#[test]
fn a_refused_read_stacks_the_68000s_group_0_frame() {
    // move.w $100000.l,d0 on a 68000 model of the family engine
    let mut ram = Ram::with(&[0x3039, 0x0010, 0x0000]);
    let mut cpu = Cpu::new(Model::M68000);
    cpu.reset(&mut ram);
    cpu.step(&mut ram);
    assert_eq!(cpu.pc, HANDLER);
    // 7 words: status word, access address, instruction register, SR, PC
    assert_eq!(cpu.a[7], 0x8000 - 14, "a group 0 frame is 7 words");
    assert_eq!(long_at(&ram, cpu.a[7] + 2), REFUSED, "access address");
    assert_eq!(
        word_at(&ram, cpu.a[7]) & 0x1F,
        0x10 | 5,
        "read, supervisor data"
    );
    assert_eq!(
        long_at(&ram, cpu.a[7] + 10),
        PROGRAM,
        "the instruction's PC"
    );
}

#[test]
fn a_refused_read_stacks_the_68010s_format_8_frame() {
    let mut ram = Ram::with(&[0x3039, 0x0010, 0x0000]);
    let mut cpu = Cpu::new(Model::M68010);
    cpu.reset(&mut ram);
    cpu.step(&mut ram);
    assert_eq!(cpu.pc, HANDLER);
    assert_eq!(
        cpu.a[7],
        0x8000 - 64,
        "a format 8 frame, as the address error one is built"
    );
    assert_eq!(
        word_at(&ram, cpu.a[7] + 6),
        0x8000 | 2 << 2,
        "format 8, bus error vector"
    );
    assert_eq!(long_at(&ram, cpu.a[7] + 2), PROGRAM, "the instruction's PC");
}
