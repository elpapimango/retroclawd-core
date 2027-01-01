//! The SM83. Count at `$FFE0-$FFE2`, result at `$FFE8`.

use super::Flat;
use crate::{Case, Probe, Subject};
use ::sm83::{Bus, Cpu};

const START: u16 = 0x0200;
/// Machine cycles.
const CLOCK_HZ: u64 = 1_048_576;
const SOURCE: u16 = 0x0300;

/// The flat RAM with a count of the machine cycles.
struct Ram {
    flat: Flat,
    cycles: u64,
}

impl Bus for Ram {
    fn read(&mut self, address: u16) -> u8 {
        self.cycles += 1;
        self.flat.0.0[usize::from(address)]
    }

    fn write(&mut self, address: u16, value: u8) {
        self.cycles += 1;
        self.flat.0.0[usize::from(address)] = value;
    }

    fn idle(&mut self) {
        self.cycles += 1;
    }

    fn pending(&self) -> u8 {
        0
    }

    fn acknowledge(&mut self, _: u8) {}

    fn stop(&mut self) -> bool {
        false
    }
}

/// ld a,$12 / add $34 / xor $ff / and $7f / or $80 / ld b,a / inc b / ld a,b / sla a / srl a / rla: A = $74.
const ALU: &[u8] = &[
    0x3E, 0x12, 0xC6, 0x34, 0xEE, 0xFF, 0xE6, 0x7F, 0xF6, 0x80, 0x47, 0x04, 0x78, 0xCB, 0x27, 0xCB,
    0x3F, 0x17,
];

/// Copy $0300-$03FF to $0400 and add up the copy: A = $80.
const MEMORY: &[u8] = &[
    0x21, 0x00, 0x03, // ld hl,$0300
    0x11, 0x00, 0x04, // ld de,$0400
    0x2A, 0x12, // ld a,(hl+) / ld (de),a
    0x1C, 0x20, 0xFB, // inc e / jr nz,-5
    0x21, 0x00, 0x04, // ld hl,$0400
    0xAF, // xor a
    0x86, 0x2C, 0x20, 0xFC, // add a,(hl) / inc l / jr nz,-4
];

/// 200 rounds with a branch taken every other time; C counts the odd rounds: 100.
const BRANCH: &[u8] = &[
    0x01, 0x00, 0x00, // ld bc,0
    0x78, 0xE6, 0x01, // ld a,b / and 1
    0x28, 0x01, 0x0C, // jr z,+1 / inc c
    0x04, 0x78, 0xFE, 0xC8, // inc b / ld a,b / cp 200
    0x20, 0xF4, // jr nz,-12
    0x79, // ld a,c
];

/// Three subroutines, 8 bytes apart from `at`.
fn subroutines(at: u16) -> Vec<u8> {
    let mut code = Vec::new();
    for (add, next) in [(1u8, Some(at + 8)), (2, Some(at + 16)), (4, None)] {
        code.extend([0xF5, 0xF1, 0xC6, add]); // push af / pop af / add a,#add
        if let Some(next) = next {
            code.push(0xCD); // call
            code.extend(next.to_le_bytes());
        }
        code.push(0xC9); // ret
    }
    code
}

/// xor a / call the first: A = 7.
fn call(subs: u16) -> Vec<u8> {
    let mut code = vec![0xAF, 0xCD];
    code.extend(subs.to_le_bytes());
    code
}

fn body(program: &str, subs: u16) -> Vec<u8> {
    let sta = |at: u8| [0xE0, at]; // ldh (at),a
    let code = match program {
        "alu" => ALU.to_vec(),
        "memory" => MEMORY.to_vec(),
        "branch" => BRANCH.to_vec(),
        "call" => call(subs),
        _ => [
            ALU,
            &sta(0xE9),
            MEMORY,
            &sta(0xEA),
            BRANCH,
            &sta(0xEB),
            &call(subs),
            &[0x21, 0xE9, 0xFF],             // ld hl,$ffe9
            &[0xAE, 0x2C, 0xAE, 0x2C, 0xAE], // xor (hl) / inc l, three times
        ]
        .concat(),
    };
    [code, sta(0xE8).to_vec()].concat()
}

/// Count the pass in $FFE0-$FFE2 and jump back.
fn tail() -> Vec<u8> {
    let mut code = vec![
        0x21, 0xE0, 0xFF, // ld hl,$ffe0
        0x34, 0x20, 0x06, 0x2C, 0x34, 0x20, 0x02, 0x2C, 0x34, // inc (hl) / jr nz / inc l ...
        0xC3,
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
    ram: Ram,
}

impl Subject for Core {
    fn run(&mut self, n: u64) -> u64 {
        let before = self.ram.cycles;
        for _ in 0..n {
            self.cpu.step(&mut self.ram);
        }
        self.ram.cycles - before
    }

    fn probe(&self) -> Probe {
        Probe {
            pc: u32::from(self.cpu.pc),
            passes: self.ram.flat.le(0xFFE0, 3),
            result: self.ram.flat.le(0xFFE8, 1),
        }
    }
}

fn load(program: &str) -> Box<dyn Subject> {
    let flat = Flat::new(START, &image(program), SOURCE);
    let mut cpu = Cpu::new();
    cpu.pc = START;
    cpu.sp = 0xFFD0;
    Box::new(Core {
        cpu,
        ram: Ram { flat, cycles: 0 },
    })
}

pub(crate) fn cases() -> Vec<Case> {
    let case = |program, expected, make| Case {
        core: "sm83",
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
