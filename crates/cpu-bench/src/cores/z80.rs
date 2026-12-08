//! The Z80 (its bus is the 6502's trait, implemented there). Count at `$8000-$8002`, result at `$8008`; `memory` copies with `LDIR`.

use super::Flat;
use crate::{Case, Probe, Subject};
use ::z80::Cpu;

const START: u16 = 0x0100;
const CLOCK_HZ: u64 = 4_000_000;
const SOURCE: u16 = 0x9000;

/// ld a,$12 / add a,$34 / xor $ff / and $7f / or $80 / ld b,a / inc b / ld a,b / sla a / srl a / rla: A = $74.
const ALU: &[u8] = &[
    0x3E, 0x12, 0xC6, 0x34, 0xEE, 0xFF, 0xE6, 0x7F, 0xF6, 0x80, 0x47, 0x04, 0x78, 0xCB, 0x27, 0xCB,
    0x3F, 0x17,
];

/// Copy $9000-$90FF to $A000 and add up the copy: A = $80.
const MEMORY: &[u8] = &[
    0x21, 0x00, 0x90, // ld hl,$9000
    0x11, 0x00, 0xA0, // ld de,$a000
    0x01, 0x00, 0x01, // ld bc,256
    0xED, 0xB0, // ldir
    0x21, 0x00, 0xA0, // ld hl,$a000
    0x06, 0x00, // ld b,0 (256 rounds)
    0xAF, // xor a
    0x86, // add a,(hl)
    0x23, // inc hl
    0x10, 0xFC, // djnz -4
];

/// 200 rounds with a jump taken every other time; A ends as the number of odd rounds: 100.
const BRANCH: &[u8] = &[
    0x06, 0xC8, // ld b,200
    0x0E, 0x00, // ld c,0
    0x78, // ld a,b
    0xE6, 0x01, // and 1
    0x28, 0x01, // jr z,+1
    0x0C, // inc c
    0x10, 0xF8, // djnz -8
    0x79, // ld a,c
];

/// `f1`, `f2` and `f3`, 8 bytes apart from `at`: each pushes, pops and adds (1, 2, 4), calling the next.
fn subroutines(at: u16) -> Vec<u8> {
    let mut code = Vec::new();
    for (add, next) in [(1u8, Some(at + 8)), (2, Some(at + 16)), (4, None)] {
        code.extend([0xF5, 0xF1, 0xC6, add]); // push af / pop af / add a,add
        if let Some(next) = next {
            code.push(0xCD); // call
            code.extend(next.to_le_bytes());
        }
        code.push(0xC9); // ret
    }
    code
}

/// xor a / call f1: A = 7.
fn call(subs: u16) -> Vec<u8> {
    let mut code = vec![0xAF, 0xCD];
    code.extend(subs.to_le_bytes());
    code
}

fn body(program: &str, subs: u16) -> Vec<u8> {
    let store = |low: u8| [0x32, low, 0x80]; // ld ($80xx),a
    match program {
        "alu" => [ALU, &store(0x08)].concat(),
        "memory" => [MEMORY, &store(0x08)].concat(),
        "branch" => [BRANCH, &store(0x08)].concat(),
        "call" => [call(subs), store(0x08).to_vec()].concat(),
        _ => [
            ALU,
            &store(0x09),
            MEMORY,
            &store(0x0A),
            BRANCH,
            &store(0x0B),
            &call(subs),
            &store(0x0C),
            // ld a,($8009) / ld hl,$800a / xor (hl) / inc hl / xor (hl) / inc hl / xor (hl)
            &[
                0x3A, 0x09, 0x80, 0x21, 0x0A, 0x80, 0xAE, 0x23, 0xAE, 0x23, 0xAE,
            ],
            &store(0x08),
        ]
        .concat(),
    }
}

/// Count the pass in $8000-$8002 and jump back.
fn tail() -> Vec<u8> {
    let mut code = vec![
        0x21, 0x00, 0x80, // ld hl,$8000
        0x34, 0x20, 0x06, // inc (hl) / jr nz,+6
        0x23, 0x34, 0x20, 0x02, // inc hl / inc (hl) / jr nz,+2
        0x23, 0x34, // inc hl / inc (hl)
        0xC3, // jp
    ];
    code.extend(START.to_le_bytes());
    code
}

fn image(program: &str) -> Vec<u8> {
    let subs = START + (body(program, 0).len() + tail().len()) as u16;
    [body(program, subs), tail(), subroutines(subs)].concat()
}

struct Core {
    cpu: Cpu,
    ram: Flat,
}

impl Subject for Core {
    fn run(&mut self, n: u64) -> u64 {
        let mut clocks = 0;
        for _ in 0..n {
            clocks += u64::from(self.cpu.step(&mut self.ram));
        }
        clocks
    }

    fn probe(&self) -> Probe {
        Probe {
            pc: u32::from(self.cpu.pc),
            passes: self.ram.le(0x8000, 3),
            result: self.ram.le(0x8008, 1),
        }
    }
}

fn load(program: &str) -> Box<dyn Subject> {
    let ram = Flat::new(START, &image(program), SOURCE);
    let mut cpu = Cpu::new();
    cpu.pc = START;
    cpu.sp = 0xFF00;
    Box::new(Core { cpu, ram })
}

pub(crate) fn cases() -> Vec<Case> {
    let case = |program, expected, make| Case {
        core: "z80",
        variant: "",
        program,
        clock_hz: Some(CLOCK_HZ),
        code: u32::from(START)..u32::from(START) + image(program).len() as u32,
        expected,
        make,
    };
    vec![
        case("alu", 0x74, || load("alu")),
        case("memory", 0x80, || load("memory")),
        case("branch", 100, || load("branch")),
        case("call", 7, || load("call")),
        case("mixed", 0x74 ^ 0x80 ^ 100 ^ 7, || load("mixed")),
    ]
}
