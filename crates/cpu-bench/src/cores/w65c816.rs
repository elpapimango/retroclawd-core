//! The 65C816 in native mode with 16-bit A, X and Y. Count at `$F0-$F3`, result at `$F8-$F9`; `memory` copies with `MVN`.

use super::Flat;
use crate::{Case, Probe, Subject};
use ::w65c816::{Bus, Cpu};

const START: u16 = 0x0200;
const CLOCK_HZ: u64 = 3_579_545;
const SOURCE: u16 = 0x0300;

impl Bus for Flat {
    fn read(&mut self, addr: u32) -> u8 {
        self.0.0[addr as usize & 0xFFFF]
    }

    fn write(&mut self, addr: u32, value: u8) {
        self.0.0[addr as usize & 0xFFFF] = value;
    }
}

/// The 6502's `alu` on 16 bits: A = $72EC.
const ALU: &[u8] = &[
    0xA9, 0x34, 0x12, // lda #$1234
    0x18, // clc
    0x69, 0x56, 0x34, // adc #$3456
    0x49, 0xFF, 0xFF, // eor #$ffff
    0x29, 0xFF, 0x7F, // and #$7fff
    0x09, 0x00, 0x80, // ora #$8000
    0xAA, 0xE8, 0x8A, // tax / inx / txa
    0x0A, 0x4A, 0x2A, // asl / lsr / rol
];

/// Copy $0300-$03FF to $0400 and add up its 128 words: A = $3F80.
const MEMORY: &[u8] = &[
    0xA9, 0xFF, 0x00, // lda #255
    0xA2, 0x00, 0x03, // ldx #$0300
    0xA0, 0x00, 0x04, // ldy #$0400
    0x54, 0x00, 0x00, // mvn 0,0
    0xA9, 0x00, 0x00, // lda #0
    0xA2, 0x00, 0x00, // ldx #0
    0x18, // clc
    0x7D, 0x00, 0x04, // adc $0400,x
    0xE8, 0xE8, // inx / inx
    0xE0, 0x00, 0x01, // cpx #$0100
    0xD0, 0xF5, // bne -11
];

/// 200 rounds with a branch taken every other time; Y counts the odd rounds: 100.
const BRANCH: &[u8] = &[
    0xA2, 0x00, 0x00, // ldx #0
    0xA0, 0x00, 0x00, // ldy #0
    0x8A, // txa
    0x29, 0x01, 0x00, // and #1
    0xF0, 0x01, // beq +1
    0xC8, // iny
    0xE8, // inx
    0xE0, 0xC8, 0x00, // cpx #200
    0xD0, 0xF3, // bne -13
];

/// `f1`, `f2` and `f3`, 10 bytes apart from `at`.
fn subroutines(at: u16) -> Vec<u8> {
    let mut code = Vec::new();
    for (add, next) in [(1u8, Some(at + 10)), (2, Some(at + 20)), (4, None)] {
        code.extend([0x48, 0x68, 0x18, 0x69, add, 0x00]); // pha / pla / clc / adc #add
        if let Some(next) = next {
            code.push(0x20); // jsr
            code.extend(next.to_le_bytes());
        }
        code.push(0x60); // rts
    }
    code
}

/// lda #0 / jsr f1: A = 7.
fn call(subs: u16) -> Vec<u8> {
    let mut code = vec![0xA9, 0x00, 0x00, 0x20];
    code.extend(subs.to_le_bytes());
    code
}

fn body(program: &str, subs: u16) -> Vec<u8> {
    let sta = |dp: u8| [0x85, dp];
    match program {
        "alu" => [ALU, &sta(0xF8)].concat(),
        "memory" => [MEMORY, &sta(0xF8)].concat(),
        "branch" => [BRANCH, &[0x84, 0xF8]].concat(), // sty $f8
        "call" => [call(subs), sta(0xF8).to_vec()].concat(),
        _ => [
            ALU,
            &sta(0xE0),
            MEMORY,
            &sta(0xE2),
            BRANCH,
            &[0x84, 0xE4],
            &call(subs),
            &sta(0xE6),
            &[0xA5, 0xE0, 0x45, 0xE2, 0x45, 0xE4, 0x45, 0xE6],
            &sta(0xF8),
        ]
        .concat(),
    }
}

/// Count the pass (two 16-bit halves) and jump back.
fn tail() -> Vec<u8> {
    let mut code = vec![0xE6, 0xF0, 0xD0, 0x02, 0xE6, 0xF2, 0x4C];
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
            passes: self.ram.le(0xF0, 4),
            result: self.ram.le(0xF8, 2),
        }
    }
}

fn load(program: &str) -> Box<dyn Subject> {
    let ram = Flat::new(START, &image(program), SOURCE);
    let mut cpu = Cpu::new();
    cpu.e = false;
    cpu.p = ::w65c816::FLAG_I;
    cpu.s = 0x01FF;
    cpu.pc = START;
    Box::new(Core { cpu, ram })
}

pub(crate) fn cases() -> Vec<Case> {
    let case = |program, expected, make| Case {
        core: "w65c816",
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
