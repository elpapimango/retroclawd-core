//! The Super FX (GSU) at 21 MHz: code in the ROM at `$8000`, its RAM instructions below. Count at `$0000-$0003`, result at
//! `$0008`. The programs do not use the code cache, so every fetch is a slow one. Every branch target has a `NOP` before it and every return lands in `NOP`s, so the programs do not
//! depend on which byte exactly a relative branch or `LINK` is measured from.

use super::Flat;
use crate::{Case, Probe, Subject};
use ::gsu::{Gsu, Mem};

const START: u16 = 0x8000;
const NOP: u8 = 0x01;
/// The SNES's master clock, which the chip counts in.
const CLOCK_HZ: u64 = 21_477_272;

/// Program bytes being put together at `START`.
#[derive(Default)]
struct Asm(Vec<u8>);

impl Asm {
    fn here(&self) -> u16 {
        START + self.0.len() as u16
    }

    fn op(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }

    /// iwt rn,#value
    fn iwt(&mut self, n: u8, value: u16) {
        self.op(&[0xF0 + n]);
        self.op(&value.to_le_bytes());
    }

    /// sm (address),rn
    fn sm(&mut self, address: u16, n: u8) {
        self.op(&[0x3E]);
        self.iwt(n, address);
    }

    /// lm rn,(address)
    fn lm(&mut self, n: u8, address: u16) {
        self.op(&[0x3D]);
        self.iwt(n, address);
    }

    /// A branch back to the `NOP` at `target`, and its delay slot.
    fn back(&mut self, opcode: u8, target: u16) {
        let offset = target.wrapping_sub(self.here() + 2) as u8;
        self.op(&[opcode, offset, NOP]);
    }

    /// loop: r12 times round from r13.
    fn repeat(&mut self) {
        self.op(&[0x3C, NOP]);
    }
}

/// The 6502's `alu` on 16 bits, left in R1 = $72EC.
fn alu(a: &mut Asm) {
    a.iwt(1, 0x1234);
    a.iwt(2, 0x3456);
    a.op(&[0x21, 0x52]); // with r1 / add r2
    a.op(&[0x21, 0x4F]); // with r1 / not
    a.iwt(2, 0x7FFF);
    a.op(&[0x21, 0x72]); // with r1 / and r2
    a.iwt(2, 0x8000);
    a.op(&[0x21, 0xC2]); // with r1 / or r2
    a.op(&[0xD1]); // inc r1
    a.op(&[0x21, 0x51, 0x21, 0x03, 0x21, 0x04]); // add r1 (shift left) / lsr / rol
}

/// Copy 128 words from $1000 to $2000 and add them up in R5 = $3F80.
fn memory(a: &mut Asm) {
    a.iwt(1, 0x1000);
    a.iwt(3, 0x2000);
    a.iwt(12, 128);
    let top = a.here() + 3;
    a.iwt(13, top);
    a.op(&[0x14, 0x41]); // to r4 / ldw (r1)
    a.op(&[0xB4, 0x33]); // from r4 / stw (r3)
    a.op(&[0xD1, 0xD1, 0xD3, 0xD3]); // inc r1 twice, inc r3 twice
    a.repeat();
    a.iwt(1, 0x2000);
    a.op(&[0xA5, 0x00]); // ibt r5,#0
    a.iwt(12, 128);
    let top = a.here() + 3;
    a.iwt(13, top);
    a.op(&[0x14, 0x41]); // to r4 / ldw (r1)
    a.op(&[0x25, 0x54]); // with r5 / add r4
    a.op(&[0xD1, 0xD1]);
    a.repeat();
}

/// 200 rounds with a branch taken every other time; R5 counts the odd rounds: 100.
fn branch(a: &mut Asm) {
    a.op(&[0xA1, 0x00, 0xA5, 0x00]); // ibt r1,#0 / ibt r5,#0
    a.iwt(2, 200);
    let top = a.here();
    a.op(&[NOP]);
    a.op(&[0xB1, 0x3E, 0x71]); // from r1 / and #1
    a.op(&[0x09, 0x02, NOP]); // beq over the inc
    a.op(&[0xD5, NOP]); // inc r5
    a.op(&[0xD1]); // inc r1
    a.op(&[0xB1, 0x3F, 0x62]); // from r1 / cmp r2
    a.back(0x08, top); // bne
}

/// Three subroutines deep, each keeping its return address in another register; R5 = 7.
fn call(a: &mut Asm, subs: [u16; 3]) {
    a.op(&[0xA5, 0x00]); // ibt r5,#0
    a.iwt(8, subs[0]);
    a.iwt(9, subs[1]);
    a.iwt(10, subs[2]);
    a.op(&[0x92, 0x98, NOP, NOP, NOP]); // link #2 / jmp r8
}

/// `f1`, `f2` and `f3`; returns where each starts.
fn subroutines(a: &mut Asm) -> [u16; 3] {
    let mut at = [0; 3];
    for (i, (add, keep)) in [(1u8, 6u8), (2, 7), (4, 0)].into_iter().enumerate() {
        at[i] = a.here();
        if keep != 0 {
            a.op(&[0x2B, 0x10 + keep]); // with r11 / to rKEEP: save the return address
        }
        a.op(&[0x25, 0x3E, 0x50 + add]); // with r5 / add #add
        if keep != 0 {
            a.op(&[0x92, 0x98 + i as u8 + 1, NOP, NOP, NOP]); // link #2 / jmp to the next
            a.op(&[0x20 + keep, 0x1B]); // with rKEEP / to r11
        }
        a.op(&[0x9B, NOP]); // jmp r11
    }
    at
}

/// The whole program, told where the subroutines are, and where they turned out to be.
fn assemble(program: &str, subs: [u16; 3]) -> (Vec<u8>, [u16; 3]) {
    let mut a = Asm::default();
    match program {
        "alu" => {
            alu(&mut a);
            a.sm(0x0008, 1);
        }
        "memory" => {
            memory(&mut a);
            a.sm(0x0008, 5);
        }
        "branch" => {
            branch(&mut a);
            a.sm(0x0008, 5);
        }
        "call" => {
            call(&mut a, subs);
            a.sm(0x0008, 5);
        }
        _ => {
            alu(&mut a);
            a.sm(0x000A, 1);
            memory(&mut a);
            a.sm(0x000C, 5);
            branch(&mut a);
            a.sm(0x000E, 5);
            call(&mut a, subs);
            a.sm(0x0010, 5);
            for (n, address) in [(1, 0x000A), (2, 0x000C), (3, 0x000E), (4, 0x0010)] {
                a.lm(n, address);
            }
            a.op(&[0x21, 0x3D, 0xC2, 0x21, 0x3D, 0xC3, 0x21, 0x3D, 0xC4]); // r1 ^= r2, r3, r4
            a.sm(0x0008, 1);
        }
    }
    // count the pass (two words) and start again
    a.lm(2, 0x0000);
    a.op(&[0xD2]); // inc r2
    a.sm(0x0000, 2);
    a.op(&[0x08, 0x0A, NOP]); // bne over the high word
    a.lm(2, 0x0002);
    a.op(&[0xD2]);
    a.sm(0x0002, 2);
    a.op(&[NOP]);
    a.iwt(15, START);
    a.op(&[NOP]);
    let at = subroutines(&mut a);
    (a.0, at)
}

fn image(program: &str) -> Vec<u8> {
    let (_, subs) = assemble(program, [0; 3]);
    assemble(program, subs).0
}

struct Core {
    gsu: Gsu,
    rom: Vec<u8>,
    ram: Flat,
}

impl Subject for Core {
    fn run(&mut self, n: u64) -> u64 {
        let mut mem = Mem {
            rom: &self.rom,
            ram: &mut self.ram.0.0,
        };
        (0..n).map(|_| u64::from(self.gsu.step(&mut mem))).sum()
    }

    fn probe(&self) -> Probe {
        Probe {
            // a stopped chip has left its program, wherever R15 points
            pc: if self.gsu.running() {
                u32::from(self.gsu.r[15])
            } else {
                0
            },
            passes: self.ram.le(0x0000, 4),
            result: self.ram.le(0x0008, 2),
        }
    }
}

fn load(program: &str) -> Box<dyn Subject> {
    let mut gsu = Gsu::default();
    gsu.write(0x3039, 1); // 21 MHz
    gsu.write(0x303A, 0x18); // the ROM and the RAM are the chip's
    gsu.write(0x301E, START as u8);
    gsu.write(0x301F, (START >> 8) as u8);
    Box::new(Core {
        gsu,
        rom: image(program),
        ram: Flat::new(START, &[], 0x1000),
    })
}

pub(crate) fn cases() -> Vec<Case> {
    let case = |program, expected, make| Case {
        core: "gsu",
        variant: "",
        program,
        clock_hz: Some(CLOCK_HZ),
        // R15 runs one or two bytes ahead of the instruction
        code: u32::from(START)..u32::from(START) + image(program).len() as u32 + 2,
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
