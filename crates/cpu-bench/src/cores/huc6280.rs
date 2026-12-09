//! The HuC6280 at its high speed, banks mapped one to one. It runs the 6502's programs; `memory` copies with `TII`. Its zero
//! page and stack are at logical `$2000` and `$2100`, so the count is at `$20F0` and the result at `$20F8`.

use super::{Flat, mos6502};
use crate::{Case, Probe, Subject};
use ::huc6280::{Bus, Cpu};

const START: u16 = 0x4000;
const CLOCK_HZ: u64 = 7_159_090;

impl Bus for Flat {
    fn read(&mut self, addr: u32) -> u8 {
        self.0.0[addr as usize & 0xFFFF]
    }

    fn write(&mut self, addr: u32, value: u8) {
        self.0.0[addr as usize & 0xFFFF] = value;
    }

    fn irq_lines(&self) -> u8 {
        0
    }

    fn st(&mut self, _port: u8, _value: u8) {}
}

/// tii $0300,$0400,$0100, then add up the copy: A = $80.
const MEMORY: &[u8] = &[
    0x73, 0x00, 0x03, 0x00, 0x04, 0x00, 0x01, // tii
    0xA2, 0x00, // ldx #0
    0xA9, 0x00, // lda #0
    0x18, // clc
    0x7D, 0x00, 0x04, // adc $0400,x
    0xE8, // inx
    0xD0, 0xF9, // bne -7
];

fn body(program: &str, subs: u16) -> Vec<u8> {
    match program {
        "memory" => [MEMORY, &[0x85, 0xF8]].concat(),
        "mixed" => {
            // the 6502's mixed body with its copy loop replaced by the block move
            let all = mos6502::body("mixed", subs);
            let copy = mos6502::body("memory", subs);
            let copy = &copy[..copy.len() - 2];
            let at = all
                .windows(copy.len())
                .position(|w| w == copy)
                .expect("mixed holds the copy");
            [&all[..at], MEMORY, &all[at + copy.len()..]].concat()
        }
        _ => mos6502::body(program, subs),
    }
}

fn image(program: &str) -> Vec<u8> {
    mos6502::assemble(START, |subs| body(program, subs))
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
            passes: self.ram.le(0x20F0, 3),
            result: self.ram.le(0x20F8, 1),
        }
    }
}

fn load(program: &str) -> Box<dyn Subject> {
    let ram = Flat::new(START, &image(program), 0x0300);
    let mut cpu = Cpu::new();
    cpu.mpr = [0, 1, 2, 3, 4, 5, 6, 7];
    cpu.pc = START;
    cpu.fast = true;
    Box::new(Core { cpu, ram })
}

pub(crate) fn cases() -> Vec<Case> {
    let case = |program, expected, make| Case {
        core: "huc6280",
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
