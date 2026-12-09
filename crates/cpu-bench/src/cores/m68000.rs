//! The two 68k cores, on one set of program bytes over 1 MiB: `rc-mc68000` (bus cycle exact) and `rc-m68k` as a 68000, as a
//! 68020 and as a 68020 with its timing on. Count (a long) at `$2000`, result (a word) at `$2008`.

use crate::{Case, Probe, Subject};
use m68k::m68000::{BusFault, FunctionCode, IackResponse, M68kBus};
use m68k::{Model, Size};

const START: u32 = 0x1000;
const STACK: u32 = 0x8_0000;
const CLOCK_68000: u64 = 7_093_790;
const CLOCK_68020: u64 = 14_187_580;

struct Ram(Box<[u8]>);

impl Ram {
    fn new(code: &[u8]) -> Self {
        let mut m = vec![0u8; 0x10_0000].into_boxed_slice();
        m[0..4].copy_from_slice(&STACK.to_be_bytes());
        m[4..8].copy_from_slice(&START.to_be_bytes());
        for i in 0..0x100 {
            m[0x3000 + i] = i as u8;
        }
        let start = START as usize;
        m[start..start + code.len()].copy_from_slice(code);
        Ram(m)
    }

    fn get(&self, addr: u32, bytes: u32) -> u32 {
        (0..bytes).fold(0, |v, i| {
            v << 8 | u32::from(self.0[(addr.wrapping_add(i) & 0xF_FFFF) as usize])
        })
    }

    fn put(&mut self, addr: u32, bytes: u32, value: u32) {
        for i in 0..bytes {
            self.0[(addr.wrapping_add(i) & 0xF_FFFF) as usize] =
                (value >> (8 * (bytes - 1 - i))) as u8;
        }
    }
}

impl M68kBus for Ram {
    fn read(
        &mut self,
        addr: u32,
        size: m68k::m68000::Size,
        _fc: FunctionCode,
    ) -> Result<u32, BusFault> {
        Ok(match size {
            m68k::m68000::Size::Byte => self.get(addr, 1),
            m68k::m68000::Size::Word => self.get(addr, 2),
        })
    }

    fn write(
        &mut self,
        addr: u32,
        size: m68k::m68000::Size,
        value: u32,
        _fc: FunctionCode,
    ) -> Result<(), BusFault> {
        match size {
            m68k::m68000::Size::Byte => self.put(addr, 1, value),
            m68k::m68000::Size::Word => self.put(addr, 2, value),
        }
        Ok(())
    }

    fn iack(&mut self, _level: u8) -> IackResponse {
        IackResponse::Autovector
    }
}

impl m68k::Bus for Ram {
    fn read(&mut self, addr: u32, size: Size, _fc: u8) -> u32 {
        self.get(addr, size.bytes())
    }

    fn write(&mut self, addr: u32, size: Size, value: u32, _fc: u8) {
        self.put(addr, size.bytes(), value);
    }
}

/// The 6502's `alu` on words: D0.w = $72EC.
const ALU: &[u16] = &[
    0x203C, 0x0000, 0x1234, // move.l #$1234,d0
    0x0680, 0x0000, 0x3456, // addi.l #$3456,d0
    0x0A40, 0xFFFF, // eori.w #$ffff,d0
    0x0240, 0x7FFF, // andi.w #$7fff,d0
    0x0040, 0x8000, // ori.w #$8000,d0
    0x2200, 0x5241, 0x2001, // move.l d0,d1 / addq.w #1,d1 / move.l d1,d0
    0xE340, 0xE248, 0xE358, // asl.w / lsr.w / rol.w #1,d0
];

/// Copy $3000-$30FF to $4000 and add up its 128 words: D0.w = $C000.
const MEMORY: &[u16] = &[
    0x41F8, 0x3000, // lea $3000.w,a0
    0x43F8, 0x4000, // lea $4000.w,a1
    0x723F, // moveq #63,d1
    0x22D8, // move.l (a0)+,(a1)+
    0x51C9, 0xFFFC, // dbf d1,-4
    0x43F8, 0x4000, // lea $4000.w,a1
    0x727F, // moveq #127,d1
    0x7000, // moveq #0,d0
    0xD059, // add.w (a1)+,d0
    0x51C9, 0xFFFC, // dbf d1,-4
];

/// 200 rounds with a branch taken every other time; D0 counts the odd rounds: 100.
const BRANCH: &[u16] = &[
    0x7200, // moveq #0,d1
    0x7000, // moveq #0,d0
    0x0801, 0x0000, // btst #0,d1
    0x6702, // beq.s +2
    0x5240, // addq.w #1,d0
    0x5241, // addq.w #1,d1
    0x0C41, 0x00C8, // cmpi.w #200,d1
    0x66F0, // bne.s -16
];

/// `f1`, `f2` and `f3`, 10 bytes apart: each pushes, pops and adds (1, 2, 4), calling the next.
const SUBROUTINES: &[u16] = &[
    0x2F00, 0x201F, 0x5240, 0x6102, 0x4E75, // f1: ... addq.w #1 / bsr.s f2 / rts
    0x2F00, 0x201F, 0x5440, 0x6102, 0x4E75, // f2: ... addq.w #2 / bsr.s f3 / rts
    0x2F00, 0x201F, 0x5840, 0x4E75, // f3: ... addq.w #4 / rts
];

/// moveq #0,d0 / jsr f1.w: D0 = 7.
fn call(subs: u32) -> [u16; 3] {
    [0x7000, 0x4EB8, subs as u16]
}

/// move.w d0,address.l
fn store(address: u16) -> [u16; 3] {
    [0x33C0, 0x0000, address]
}

fn body(program: &str, subs: u32) -> Vec<u16> {
    match program {
        "alu" => [ALU, &store(0x2008)].concat(),
        "memory" => [MEMORY, &store(0x2008)].concat(),
        "branch" => [BRANCH, &store(0x2008)].concat(),
        "call" => [call(subs), store(0x2008)].concat(),
        _ => [
            ALU,
            &store(0x200A),
            MEMORY,
            &store(0x200C),
            BRANCH,
            &store(0x200E),
            &call(subs),
            &store(0x2010),
            &[
                0x3039, 0x0000, 0x200A, // move.w $200a,d0
                0x3239, 0x0000, 0x200C, 0xB340, // move.w $200c,d1 / eor.w d1,d0
                0x3239, 0x0000, 0x200E, 0xB340, // $200e
                0x3239, 0x0000, 0x2010, 0xB340, // $2010
            ],
            &store(0x2008),
        ]
        .concat(),
    }
}

/// addq.l #1,$2000.l / jmp START.l
const TAIL: &[u16] = &[0x52B9, 0x0000, 0x2000, 0x4EF9, 0x0000, START as u16];

fn image(program: &str) -> Vec<u8> {
    let subs = START + 2 * (body(program, 0).len() + TAIL.len()) as u32;
    [body(program, subs), TAIL.to_vec(), SUBROUTINES.to_vec()]
        .concat()
        .into_iter()
        .flat_map(u16::to_be_bytes)
        .collect()
}

fn probe(pc: u32, ram: &Ram) -> Probe {
    Probe {
        pc,
        passes: ram.get(0x2000, 4),
        result: ram.get(0x2008, 2),
    }
}

struct Exact {
    cpu: m68k::m68000::Cpu,
    ram: Ram,
}

impl Subject for Exact {
    fn run(&mut self, n: u64) -> u64 {
        let mut clocks = 0;
        for _ in 0..n {
            clocks += u64::from(self.cpu.step(&mut self.ram));
        }
        clocks
    }

    fn probe(&self) -> Probe {
        probe(self.cpu.pc, &self.ram)
    }
}

struct Family {
    cpu: m68k::Cpu,
    ram: Ram,
}

impl Subject for Family {
    fn run(&mut self, n: u64) -> u64 {
        let mut clocks = 0;
        for _ in 0..n {
            clocks += u64::from(self.cpu.step(&mut self.ram));
        }
        clocks
    }

    fn probe(&self) -> Probe {
        probe(self.cpu.pc, &self.ram)
    }
}

fn exact(program: &str) -> Box<dyn Subject> {
    let mut ram = Ram::new(&image(program));
    let mut cpu = m68k::m68000::Cpu::new();
    cpu.reset(&mut ram);
    Box::new(Exact { cpu, ram })
}

fn family(program: &str, model: Model, timing: bool) -> Box<dyn Subject> {
    let mut ram = Ram::new(&image(program));
    let mut cpu = m68k::Cpu::new(model);
    cpu.reset(&mut ram);
    cpu.timing = timing;
    if timing {
        // the instruction cache on, as the system leaves it
        cpu.cacr = 1;
    }
    Box::new(Family { cpu, ram })
}

/// The four settings' rows for one program.
macro_rules! rows {
    ($program:literal, $expected:expr) => {{
        let case = |core, variant, clock_hz, make| Case {
            core,
            variant,
            program: $program,
            clock_hz,
            code: START..START + image($program).len() as u32,
            expected: $expected,
            make,
        };
        [
            case("mc68000", "", Some(CLOCK_68000), || exact($program)),
            // `rc-m68k`'s clocks are estimates unless its timing is on, so those rows have no times-real figure
            case("m68k", "68000", None, || {
                family($program, Model::M68000, false)
            }),
            case("m68k", "68020", None, || {
                family($program, Model::M68020, false)
            }),
            case("m68k", "68020 timing", Some(CLOCK_68020), || {
                family($program, Model::M68020, true)
            }),
        ]
    }};
}

pub(crate) fn cases() -> Vec<Case> {
    let mut all: Vec<Case> = [
        rows!("alu", 0x72EC),
        rows!("memory", 0xC000),
        rows!("branch", 100),
        rows!("call", 7),
        rows!("mixed", 0x72EC ^ 0xC000 ^ 100 ^ 7),
    ]
    .into_iter()
    .flatten()
    .collect();
    // one core's rows together
    all.sort_by_key(|c| (c.core, c.variant));
    all
}
