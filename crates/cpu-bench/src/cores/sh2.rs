//! The SH-2 with its cache on (the usual case: code and data come from the cache) and off (every access goes to the bus).
//! Count (a long) at `$2000`, result (a long) at `$2008`.

use super::Flat;
use crate::{Case, Probe, Subject};
use ::sh2::{Bus, Cpu, Size};

const START: u16 = 0x1000;
const SETUP: u16 = 0x0800;
const SOURCE: u16 = 0x3000;
const CLOCK_HZ: u64 = 23_011_361;

impl Bus for Flat {
    fn read(&mut self, addr: u32, size: Size, now: u64) -> (u32, u64) {
        let a = addr as usize & 0xFFFF;
        let m = &self.0.0;
        let v = match size {
            Size::Byte => u32::from(m[a]),
            Size::Word => u32::from(u16::from_be_bytes([m[a], m[a | 1]])),
            Size::Long => u32::from_be_bytes([m[a], m[a | 1], m[a | 2], m[a | 3]]),
        };
        (v, now + 1)
    }

    fn write(&mut self, addr: u32, size: Size, value: u32, now: u64) -> u64 {
        let a = addr as usize & 0xFFFF;
        let n = size.bytes() as usize;
        self.0.0[a..a + n].copy_from_slice(&value.to_be_bytes()[4 - n..]);
        now + 1
    }
}

/// mov #$12,r0 / add / xor / and / or / mov r0,r1 / add #1,r1 / mov r1,r0 / shll / shlr / rotl: R0 = $174.
const ALU: &[u16] = &[
    0xE012, 0x7034, 0xCAFF, 0xC97F, 0xCB80, 0x6103, 0x7101, 0x6013, 0x4000, 0x4001, 0x4004,
];

/// Copy $3000-$30FF to $4000 and add up its 64 longs: R0 = $9FE02040.
const MEMORY: &[u16] = &[
    0xE230, 0x4218, // mov #$30,r2 / shll8 r2
    0xE340, 0x4318, // mov #$40,r3 / shll8 r3
    0xE140, // mov #64,r1
    0x6026, 0x2302, // mov.l @r2+,r0 / mov.l r0,@r3
    0x4110, 0x8FFB, 0x7304, // dt r1 / bf/s -10 / add #4,r3
    0xE340, 0x4318, // mov #$40,r3 / shll8 r3
    0xE000, 0xE140, // mov #0,r0 / mov #64,r1
    0x6236, // mov.l @r3+,r2
    0x4110, 0x8FFC, 0x302C, // dt r1 / bf/s -8 / add r2,r0
];

/// 200 rounds with a branch taken every other time; R0 counts the odd rounds: 100.
const BRANCH: &[u16] = &[
    0xE100, 0xE000, // mov #0,r1 / mov #0,r0
    0xE264, 0x4200, // mov #100,r2 / shll r2
    0x6313, 0x4301, // mov r1,r3 / shlr r3
    0x8B00, 0x7001, // bf +0 / add #1,r0
    0x7101, // add #1,r1
    0x3210, 0x8BF8, // cmp/eq r1,r2 / bf -16
];

/// `f1`, `f2` and `f3`, 16 bytes apart: each pushes, pops and adds (1, 2, 4), calling the next.
const SUBROUTINES: &[u16] = &[
    0x2F06, 0x60F6, 0x4F22, 0xB003, 0x7001, 0x4F26, 0x000B, 0x0009, // f1: bsr f2 / add #1,r0
    0x2F06, 0x60F6, 0x4F22, 0xB003, 0x7002, 0x4F26, 0x000B, 0x0009, // f2: bsr f3 / add #2,r0
    0x2F06, 0x60F6, 0x000B, 0x7004, // f3: rts / add #4,r0
];

/// mov #$20,r14 / shll8 r14, at the start of every pass.
const HEAD: &[u16] = &[0xEE20, 0x4E18];

/// Store the result, count the pass.
const TAIL: &[u16] = &[0x1E02, 0x61E2, 0x7101, 0x2E12];

/// A BRA (`$A000`) or BSR (`$B000`) in word `at` to word `to`, with a NOP in its slot.
fn go(op: u16, at: usize, to: usize) -> [u16; 2] {
    [op | (to as i32 - at as i32 - 2) as u16 & 0xFFF, 9]
}

fn image(program: &str) -> Vec<u8> {
    let mut code = HEAD.to_vec();
    let mut call = None;
    match program {
        "alu" => code.extend(ALU),
        "memory" => code.extend(MEMORY),
        "branch" => code.extend(BRANCH),
        _ => {
            if program == "mixed" {
                for (part, keep) in [(ALU, 0x6803), (MEMORY, 0x6903), (BRANCH, 0x6A03)] {
                    code.extend(part);
                    code.push(keep); // mov r0,r8 / r9 / r10
                }
            }
            code.push(0xE000); // mov #0,r0
            call = Some(code.len());
            code.extend([0, 0]);
            if program == "mixed" {
                code.extend([0x208A, 0x209A, 0x20AA]); // xor r8,r0 / r9 / r10
            }
        }
    }
    code.extend(TAIL);
    code.extend(go(0xA000, code.len(), 0));
    if let Some(at) = call {
        let subs = code.len();
        code[at..at + 2].copy_from_slice(&go(0xB000, at, subs));
        code.extend(SUBROUTINES);
    }
    code.into_iter().flat_map(u16::to_be_bytes).collect()
}

struct Core {
    cpu: Cpu,
    ram: Flat,
}

impl Core {
    fn long(&self, a: usize) -> u32 {
        u32::from_be_bytes(self.ram.0.0[a..a + 4].try_into().unwrap())
    }
}

impl Subject for Core {
    fn run(&mut self, n: u64) -> u64 {
        let t = self.cpu.t;
        for _ in 0..n {
            self.cpu.step(&mut self.ram);
        }
        self.cpu.t - t
    }

    fn probe(&self) -> Probe {
        Probe {
            pc: self.cpu.pc,
            passes: self.long(0x2000),
            result: self.long(0x2008),
        }
    }
}

fn load(program: &str, cached: bool) -> Box<dyn Subject> {
    let mut ram = Flat::new(START, &image(program), SOURCE);
    // mov #-2,r4 / shll8 r4 / add #73,r4 / add #73,r4 / mov #$11,r0 / mov.b r0,@r4: the cache control register
    let setup = [0xE4FEu16, 0x4418, 0x7449, 0x7449, 0xE011, 0x2400];
    let at = usize::from(SETUP);
    for (i, b) in setup.into_iter().flat_map(u16::to_be_bytes).enumerate() {
        ram.0.0[at + i] = b;
    }
    let mut cpu = Cpu::new(false);
    cpu.r[15] = 0x8000;
    if cached {
        cpu.jump(SETUP.into());
        for _ in setup {
            cpu.step(&mut ram);
        }
    }
    cpu.jump(START.into());
    Box::new(Core { cpu, ram })
}

pub(crate) fn cases() -> Vec<Case> {
    let case = |variant, program, expected, make| Case {
        core: "sh2",
        variant,
        program,
        clock_hz: Some(CLOCK_HZ),
        code: u32::from(START)..u32::from(START) + image(program).len() as u32,
        expected,
        make,
    };
    let mixed = 0x174 ^ 0x9FE0_2040 ^ 100 ^ 7;
    vec![
        case("cached", "alu", 0x174, || load("alu", true)),
        case("cached", "memory", 0x9FE0_2040, || load("memory", true)),
        case("cached", "branch", 100, || load("branch", true)),
        case("cached", "call", 7, || load("call", true)),
        case("cached", "mixed", mixed, || load("mixed", true)),
        case("uncached", "alu", 0x174, || load("alu", false)),
        case("uncached", "memory", 0x9FE0_2040, || load("memory", false)),
        case("uncached", "branch", 100, || load("branch", false)),
        case("uncached", "call", 7, || load("call", false)),
        case("uncached", "mixed", mixed, || load("mixed", false)),
    ]
}
