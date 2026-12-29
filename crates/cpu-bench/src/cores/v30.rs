//! The V30, everything in one segment. Count at `$F0-$F3`, result at `$F8-$F9`; `memory` copies with `REP MOVBKW`.

use super::Flat;
use crate::{Case, Probe, Subject};
use ::v30::{Bus, Cpu, PS, SP};

const START: u16 = 0x0200;
const CLOCK_HZ: u64 = 8_000_000;
const SOURCE: u16 = 0x0300;

impl Bus for Flat {
    fn read8(&mut self, addr: u32) -> u8 {
        self.0.0[addr as usize & 0xFFFF]
    }

    fn write8(&mut self, addr: u32, value: u8) {
        self.0.0[addr as usize & 0xFFFF] = value;
    }

    fn in8(&mut self, _: u16) -> u8 {
        0xFF
    }

    fn out8(&mut self, _: u16, _: u8) {}

    fn interrupt_vector(&mut self) -> u8 {
        0xFF
    }
}

/// The 65C816's `alu`: AW = $72EC.
const ALU: &[u8] = &[
    0xB8, 0x34, 0x12, // mov aw,$1234
    0x05, 0x56, 0x34, // add aw,$3456
    0x35, 0xFF, 0xFF, // xor aw,$ffff
    0x25, 0xFF, 0x7F, // and aw,$7fff
    0x0D, 0x00, 0x80, // or aw,$8000
    0x8B, 0xC8, 0x41, 0x8B, 0xC1, // mov cw,aw / inc cw / mov aw,cw
    0xD1, 0xE0, 0xD1, 0xE8, 0xD1, 0xD0, // shl aw,1 / shr aw,1 / rolc aw,1
];

/// Copy $0300-$03FF to $0400 and add up its 128 words: AW = $3F80.
const MEMORY: &[u8] = &[
    0xB9, 0x80, 0x00, // mov cw,128
    0xBE, 0x00, 0x03, // mov ix,$0300
    0xBF, 0x00, 0x04, // mov iy,$0400
    0xF3, 0xA5, // rep movbkw
    0xB8, 0x00, 0x00, // mov aw,0
    0xBB, 0x00, 0x00, // mov bw,0
    0x03, 0x87, 0x00, 0x04, // add aw,[bw+$0400]
    0x43, 0x43, // inc bw / inc bw
    0x81, 0xFB, 0x00, 0x01, // cmp bw,$0100
    0x75, 0xF4, // bnz -12
];

/// 200 rounds with a branch taken every other time; DW counts the odd rounds: 100.
const BRANCH: &[u8] = &[
    0xB9, 0x00, 0x00, // mov cw,0
    0xBA, 0x00, 0x00, // mov dw,0
    0x8B, 0xC1, // mov aw,cw
    0x25, 0x01, 0x00, // and aw,1
    0x74, 0x01, // bz +1
    0x42, // inc dw
    0x41, // inc cw
    0x81, 0xF9, 0xC8, 0x00, // cmp cw,200
    0x75, 0xF1, // bnz -15
];

/// `f1`, `f2` and `f3` one after the other: push aw / pop aw / add aw,n / call the next / ret.
const SUBROUTINES: &[u8] = &[
    0x50, 0x58, 0x05, 0x01, 0x00, 0xE8, 0x01, 0x00, 0xC3, // f1
    0x50, 0x58, 0x05, 0x02, 0x00, 0xE8, 0x01, 0x00, 0xC3, // f2
    0x50, 0x58, 0x05, 0x04, 0x00, 0xC3, // f3
];

/// Program code at START, then the pass counter, then the subroutines a call goes to.
fn image(program: &str) -> Vec<u8> {
    let store_aw = |a: u8| [0xA3, a, 0x00];
    let store_dw = |a: u8| [0x89, 0x16, a, 0x00];
    // mov aw,0 / call f1 (the distance is filled in below)
    let call = [0xB8, 0x00, 0x00, 0xE8, 0x00, 0x00];
    let mut call_at = None;
    let mut code = match program {
        "alu" => [ALU, &store_aw(0xF8)].concat(),
        "memory" => [MEMORY, &store_aw(0xF8)].concat(),
        "branch" => [BRANCH, &store_dw(0xF8)].concat(),
        "call" => {
            call_at = Some(4);
            [&call[..], &store_aw(0xF8)].concat()
        }
        _ => {
            let parts = [
                ALU,
                &store_aw(0xE0),
                MEMORY,
                &store_aw(0xE2),
                BRANCH,
                &store_dw(0xE4),
            ]
            .concat();
            call_at = Some(parts.len() + 4);
            let xor = [
                0x33, 0x06, 0xE0, 0x00, 0x33, 0x06, 0xE2, 0x00, 0x33, 0x06, 0xE4, 0x00,
            ];
            [&parts[..], &call, &xor, &store_aw(0xF8)].concat()
        }
    };
    // inc word [$f0] / bnz +4 / inc word [$f2] / br START
    code.extend([
        0xFF, 0x06, 0xF0, 0x00, 0x75, 0x04, 0xFF, 0x06, 0xF2, 0x00, 0xE9,
    ]);
    let back = 0u16.wrapping_sub(code.len() as u16 + 2);
    code.extend(back.to_le_bytes());
    if let Some(at) = call_at {
        let distance = (code.len() - at - 2) as u16;
        code[at..at + 2].copy_from_slice(&distance.to_le_bytes());
        code.extend(SUBROUTINES);
    }
    code
}

struct Core {
    cpu: Cpu,
    ram: Flat,
}

impl Subject for Core {
    fn run(&mut self, n: u64) -> u64 {
        let mut clocks = 0;
        for _ in 0..n {
            clocks += self.cpu.step(&mut self.ram, i32::MAX) as u64;
        }
        clocks
    }

    fn probe(&self) -> Probe {
        Probe {
            pc: self.cpu.pc(),
            passes: self.ram.le(0xF0, 4),
            result: self.ram.le(0xF8, 2),
        }
    }
}

fn load(program: &str) -> Box<dyn Subject> {
    let ram = Flat::new(START, &image(program), SOURCE);
    let mut cpu = Cpu::new();
    cpu.s[PS] = 0;
    cpu.ip = START;
    cpu.r[SP] = 0x8000;
    Box::new(Core { cpu, ram })
}

pub(crate) fn cases() -> Vec<Case> {
    let case = |program, expected, make| Case {
        core: "v30",
        variant: "",
        program,
        clock_hz: Some(CLOCK_HZ),
        code: u32::from(START)..u32::from(START) + image(program).len() as u32,
        expected,
        make,
    };
    vec![
        case("alu", 0x72EC, || load("alu")),
        case("memory", 0x3F80, || load("memory")),
        case("branch", 100, || load("branch")),
        case("call", 7, || load("call")),
        case("mixed", 0x72EC ^ 0x3F80 ^ 100 ^ 7, || load("mixed")),
    ]
}
