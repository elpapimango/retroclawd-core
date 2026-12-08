//! The NMOS 6502 over 64 KiB. Every program ends its pass by counting it in `$F0-$F2` and starts again; its result is at `$F8`.

use crate::{Case, Probe, Subject};
use ::mos6502::{Bus, Cpu};

const START: u16 = 0x0200;
const CLOCK_HZ: u64 = 985_248;

struct Ram(Box<[u8; 0x1_0000]>);

impl Bus for Ram {
    fn read(&mut self, addr: u16) -> u8 {
        self.0[usize::from(addr)]
    }

    fn write(&mut self, addr: u16, val: u8) {
        self.0[usize::from(addr)] = val;
    }
}

struct Core {
    cpu: Cpu,
    ram: Ram,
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
        let m = &self.ram.0;
        Probe {
            pc: u32::from(self.cpu.pc),
            passes: u32::from_le_bytes([m[0xF0], m[0xF1], m[0xF2], 0]),
            result: u32::from(m[0xF8]),
        }
    }
}

/// lda #$12 / clc / adc #$34 / eor #$ff / and #$7f / ora #$80 / tax / inx / txa / asl / lsr / rol: A ends as $74.
const ALU: &[u8] = &[
    0xA9, 0x12, 0x18, 0x69, 0x34, 0x49, 0xFF, 0x29, 0x7F, 0x09, 0x80, 0xAA, 0xE8, 0x8A, 0x0A, 0x4A,
    0x2A,
];

/// Copy $0300-$03FF to $0400 and add up the copy: A = $80 (the sum of 0-255).
const MEMORY: &[u8] = &[
    0xA2, 0x00, // ldx #0
    0xBD, 0x00, 0x03, // lda $0300,x
    0x9D, 0x00, 0x04, // sta $0400,x
    0xE8, // inx
    0xD0, 0xF7, // bne -9
    0xA9, 0x00, // lda #0
    0x18, // clc
    0x7D, 0x00, 0x04, // adc $0400,x
    0xE8, // inx
    0xD0, 0xF9, // bne -7
];

/// 200 rounds with a branch taken every other time; Y counts the odd rounds: 100.
const BRANCH: &[u8] = &[
    0xA2, 0x00, // ldx #0
    0xA0, 0x00, // ldy #0
    0x8A, // txa
    0x29, 0x01, // and #1
    0xF0, 0x01, // beq +1
    0xC8, // iny
    0xE8, // inx
    0xE0, 0xC8, // cpx #200
    0xD0, 0xF5, // bne -11
];

/// `f1`, `f2` and `f3`, 9 bytes apart from `at`: each pushes, pops and adds (1, 2, 4), calling the next.
fn subroutines(at: u16) -> Vec<u8> {
    let mut code = Vec::new();
    for (add, next) in [(1u8, Some(at + 9)), (2, Some(at + 18)), (4, None)] {
        code.extend([0x48, 0x68, 0x18, 0x69, add]); // pha / pla / clc / adc #add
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
    let mut code = vec![0xA9, 0x00, 0x20];
    code.extend(subs.to_le_bytes());
    code
}

/// The body of a program; `subs` is where the subroutines will be.
fn body(program: &str, subs: u16) -> Vec<u8> {
    let sta = |zp: u8| [0x85, zp];
    match program {
        "alu" => [ALU, &sta(0xF8)].concat(),
        "memory" => [MEMORY, &sta(0xF8)].concat(),
        "branch" => [BRANCH, &[0x84, 0xF8]].concat(), // sty $f8
        "call" => [call(subs), sta(0xF8).to_vec()].concat(),
        // all four, their results folded together
        _ => [
            ALU,
            &sta(0xF9),
            MEMORY,
            &sta(0xFA),
            BRANCH,
            &[0x84, 0xFB],
            &call(subs),
            &sta(0xFC),
            &[0xA5, 0xF9, 0x45, 0xFA, 0x45, 0xFB, 0x45, 0xFC], // lda $f9 / eor $fa, $fb, $fc
            &sta(0xF8),
        ]
        .concat(),
    }
}

/// Count the pass and jump back.
fn tail() -> Vec<u8> {
    let mut code = vec![
        0xE6, 0xF0, 0xD0, 0x06, 0xE6, 0xF1, 0xD0, 0x02, 0xE6, 0xF2, 0x4C,
    ];
    code.extend(START.to_le_bytes());
    code
}

fn image(program: &str) -> Vec<u8> {
    let subs = START + (body(program, 0).len() + tail().len()) as u16;
    [body(program, subs), tail(), subroutines(subs)].concat()
}

fn load(program: &str) -> Box<dyn Subject> {
    let mut ram = Ram(Box::new([0; 0x1_0000]));
    for i in 0..0x100 {
        ram.0[0x300 + i] = i as u8;
    }
    let code = image(program);
    let start = usize::from(START);
    ram.0[start..start + code.len()].copy_from_slice(&code);
    let mut cpu = Cpu::new();
    cpu.pc = START;
    cpu.sp = 0xFF;
    Box::new(Core { cpu, ram })
}

pub(crate) fn cases() -> Vec<Case> {
    let case = |program, expected, make| Case {
        core: "mos6502",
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
