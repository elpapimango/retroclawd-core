//! The SPC700. Count at `$E0-$E2`, result at `$E8` (direct page 0).

use super::Flat;
use crate::{Case, Probe, Subject};
use ::spc700::{Bus, Cpu};

const START: u16 = 0x0200;
const CLOCK_HZ: u64 = 1_024_000;
const SOURCE: u16 = 0x0300;

impl Bus for Flat {
    fn read(&mut self, addr: u16) -> u8 {
        self.0.0[usize::from(addr)]
    }

    fn write(&mut self, addr: u16, value: u8) {
        self.0.0[usize::from(addr)] = value;
    }
}

/// mov a,#$12 / clrc / adc / eor / and / or / mov x,a / inc x / mov a,x / asl / lsr / rol: A = $74.
const ALU: &[u8] = &[
    0xE8, 0x12, 0x60, 0x88, 0x34, 0x48, 0xFF, 0x28, 0x7F, 0x08, 0x80, 0x5D, 0x3D, 0x7D, 0x1C, 0x5C,
    0x3C,
];

/// Copy $0300-$03FF to $0400 and add up the copy: A = $80.
const MEMORY: &[u8] = &[
    0xCD, 0x00, // mov x,#0
    0xF5, 0x00, 0x03, // mov a,$0300+x
    0xD5, 0x00, 0x04, // mov $0400+x,a
    0x3D, // inc x
    0xD0, 0xF7, // bne -9
    0xE8, 0x00, // mov a,#0
    0x60, // clrc
    0x95, 0x00, 0x04, // adc a,$0400+x
    0x3D, // inc x
    0xD0, 0xF9, // bne -7
];

/// 200 rounds with a branch taken every other time; Y counts the odd rounds: 100.
const BRANCH: &[u8] = &[
    0xCD, 0x00, // mov x,#0
    0x8D, 0x00, // mov y,#0
    0x7D, // mov a,x
    0x28, 0x01, // and a,#1
    0xF0, 0x01, // beq +1
    0xFC, // inc y
    0x3D, // inc x
    0xC8, 0xC8, // cmp x,#200
    0xD0, 0xF5, // bne -11
];

/// `f1`, `f2` and `f3`, 9 bytes apart from `at`.
fn subroutines(at: u16) -> Vec<u8> {
    let mut code = Vec::new();
    for (add, next) in [(1u8, Some(at + 9)), (2, Some(at + 18)), (4, None)] {
        code.extend([0x2D, 0xAE, 0x60, 0x88, add]); // push a / pop a / clrc / adc a,#add
        if let Some(next) = next {
            code.push(0x3F); // call
            code.extend(next.to_le_bytes());
        }
        code.push(0x6F); // ret
    }
    code
}

/// mov a,#0 / call f1: A = 7.
fn call(subs: u16) -> Vec<u8> {
    let mut code = vec![0xE8, 0x00, 0x3F];
    code.extend(subs.to_le_bytes());
    code
}

fn body(program: &str, subs: u16) -> Vec<u8> {
    let sta = |dp: u8| [0xC4, dp]; // mov dp,a
    match program {
        "alu" => [ALU, &sta(0xE8)].concat(),
        "memory" => [MEMORY, &sta(0xE8)].concat(),
        "branch" => [BRANCH, &[0xCB, 0xE8]].concat(), // mov $e8,y
        "call" => [call(subs), sta(0xE8).to_vec()].concat(),
        _ => [
            ALU,
            &sta(0xE9),
            MEMORY,
            &sta(0xEA),
            BRANCH,
            &[0xCB, 0xEB],
            &call(subs),
            &sta(0xEC),
            &[0xE4, 0xE9, 0x44, 0xEA, 0x44, 0xEB, 0x44, 0xEC], // mov a,$e9 / eor a,$ea.. $ec
            &sta(0xE8),
        ]
        .concat(),
    }
}

/// Count the pass in $E0-$E2 and jump back.
fn tail() -> Vec<u8> {
    let mut code = vec![
        0xAB, 0xE0, 0xD0, 0x06, 0xAB, 0xE1, 0xD0, 0x02, 0xAB, 0xE2, 0x5F,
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
            passes: self.ram.le(0xE0, 3),
            result: self.ram.le(0xE8, 1),
        }
    }
}

fn load(program: &str) -> Box<dyn Subject> {
    let ram = Flat::new(START, &image(program), SOURCE);
    let mut cpu = Cpu::new();
    cpu.pc = START;
    cpu.sp = 0xEF;
    Box::new(Core { cpu, ram })
}

pub(crate) fn cases() -> Vec<Case> {
    let case = |program, expected, make| Case {
        core: "spc700",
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
