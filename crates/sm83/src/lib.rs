//! The Game Boy's processor, Sharp's SM83: an 8080 relative with some of the Z80's additions. Every machine cycle (four clocks)
//! is one call of the [`Bus`], in the order the hardware makes them, so a machine can bring its chips up to date at each.
#![forbid(unsafe_code)]

pub mod disassemble;

use serde::{Deserialize, Serialize};

/// What the processor is wired to. Each of `read`, `write` and `idle` is one machine cycle.
pub trait Bus {
    fn read(&mut self, address: u16) -> u8;
    fn write(&mut self, address: u16, value: u8);
    fn idle(&mut self);
    /// The interrupts asked for and enabled (`IE & IF`, five bits). Takes no time.
    fn pending(&self) -> u8;
    /// The interrupt whose bit this is has been taken.
    fn acknowledge(&mut self, bit: u8);
    /// `STOP`: true when the machine used it to change its speed and goes on.
    fn stop(&mut self) -> bool;
}

pub const Z: u8 = 0x80;
pub const N: u8 = 0x40;
pub const H: u8 = 0x20;
pub const C: u8 = 0x10;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    Run,
    /// Waits for an interrupt.
    Halt,
    /// Waits for a key.
    Stop,
    /// One of the eleven codes that are no instruction: nothing but a reset helps.
    Locked,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cpu {
    pub a: u8,
    pub f: u8,
    pub b: u8,
    pub c: u8,
    pub d: u8,
    pub e: u8,
    pub h: u8,
    pub l: u8,
    pub sp: u16,
    pub pc: u16,
    pub ime: bool,
    /// `EI` enables the interrupts after the instruction behind it.
    ei_pending: bool,
    /// `HALT` with an interrupt waiting and interrupts off: the next opcode byte is read twice.
    halt_bug: bool,
    pub mode: Mode,
}

impl Cpu {
    pub fn new() -> Self {
        Self::default()
    }

    /// One instruction, or one machine cycle of waiting, or the five cycles in which an interrupt is taken.
    pub fn step(&mut self, bus: &mut impl Bus) {
        match self.mode {
            Mode::Locked | Mode::Stop => return bus.idle(),
            Mode::Halt => {
                if bus.pending() == 0 {
                    return bus.idle();
                }
                self.mode = Mode::Run;
            }
            Mode::Run => {}
        }
        if self.ime && bus.pending() != 0 {
            return self.interrupt(bus);
        }
        let enable = std::mem::take(&mut self.ei_pending);
        let op = bus.read(self.pc);
        if self.halt_bug {
            self.halt_bug = false;
        } else {
            self.pc = self.pc.wrapping_add(1);
        }
        // the instruction behind EI runs before an interrupt can be taken, and DI there wins
        if enable {
            self.ime = true;
        }
        self.execute(op, bus);
    }

    fn interrupt(&mut self, bus: &mut impl Bus) {
        self.ime = false;
        self.ei_pending = false;
        bus.idle();
        bus.idle();
        let [low, high] = self.pc.to_le_bytes();
        self.sp = self.sp.wrapping_sub(1);
        bus.write(self.sp, high);
        // which one is decided here: the first push may have changed what is asked for
        let which = bus.pending();
        self.sp = self.sp.wrapping_sub(1);
        bus.write(self.sp, low);
        if which == 0 {
            self.pc = 0;
        } else {
            let bit = which.trailing_zeros() as u8;
            bus.acknowledge(bit);
            self.pc = 0x40 + 8 * u16::from(bit);
        }
        bus.idle();
    }

    pub fn bc(&self) -> u16 {
        u16::from_be_bytes([self.b, self.c])
    }

    pub fn de(&self) -> u16 {
        u16::from_be_bytes([self.d, self.e])
    }

    pub fn hl(&self) -> u16 {
        u16::from_be_bytes([self.h, self.l])
    }

    pub fn af(&self) -> u16 {
        u16::from_be_bytes([self.a, self.f])
    }

    fn set_hl(&mut self, v: u16) {
        [self.h, self.l] = v.to_be_bytes();
    }

    fn flag(&self, f: u8) -> bool {
        self.f & f != 0
    }

    fn set_flags(&mut self, z: bool, n: bool, h: bool, c: bool) {
        self.f = u8::from(z) << 7 | u8::from(n) << 6 | u8::from(h) << 5 | u8::from(c) << 4;
    }

    fn imm(&mut self, bus: &mut impl Bus) -> u8 {
        let v = bus.read(self.pc);
        self.pc = self.pc.wrapping_add(1);
        v
    }

    fn imm16(&mut self, bus: &mut impl Bus) -> u16 {
        let low = self.imm(bus);
        u16::from_le_bytes([low, self.imm(bus)])
    }

    /// The operand of three bits: B C D E H L (HL) A.
    fn get(&mut self, r: u8, bus: &mut impl Bus) -> u8 {
        match r & 7 {
            0 => self.b,
            1 => self.c,
            2 => self.d,
            3 => self.e,
            4 => self.h,
            5 => self.l,
            6 => bus.read(self.hl()),
            _ => self.a,
        }
    }

    fn put(&mut self, r: u8, v: u8, bus: &mut impl Bus) {
        match r & 7 {
            0 => self.b = v,
            1 => self.c = v,
            2 => self.d = v,
            3 => self.e = v,
            4 => self.h = v,
            5 => self.l = v,
            6 => bus.write(self.hl(), v),
            _ => self.a = v,
        }
    }

    /// The register pair of two bits: BC DE HL SP.
    fn pair(&self, r: u8) -> u16 {
        match r & 3 {
            0 => self.bc(),
            1 => self.de(),
            2 => self.hl(),
            _ => self.sp,
        }
    }

    fn set_pair(&mut self, r: u8, v: u16) {
        match r & 3 {
            0 => [self.b, self.c] = v.to_be_bytes(),
            1 => [self.d, self.e] = v.to_be_bytes(),
            2 => self.set_hl(v),
            _ => self.sp = v,
        }
    }

    fn condition(&self, op: u8) -> bool {
        let flag = if op & 0x10 == 0 { Z } else { C };
        self.flag(flag) == (op & 0x08 != 0)
    }

    fn push(&mut self, v: u16, bus: &mut impl Bus) {
        let [low, high] = v.to_le_bytes();
        bus.idle();
        self.sp = self.sp.wrapping_sub(1);
        bus.write(self.sp, high);
        self.sp = self.sp.wrapping_sub(1);
        bus.write(self.sp, low);
    }

    fn pop(&mut self, bus: &mut impl Bus) -> u16 {
        let low = bus.read(self.sp);
        let high = bus.read(self.sp.wrapping_add(1));
        self.sp = self.sp.wrapping_add(2);
        u16::from_le_bytes([low, high])
    }

    fn alu(&mut self, what: u8, v: u8) {
        let a = self.a;
        let carry = u8::from(self.flag(C));
        match what & 7 {
            w @ (0 | 1) => {
                let c = carry * w;
                let sum = u16::from(a) + u16::from(v) + u16::from(c);
                self.a = sum as u8;
                self.set_flags(self.a == 0, false, (a & 15) + (v & 15) + c > 15, sum > 0xFF);
            }
            w @ (2 | 3 | 7) => {
                let c = if w == 3 { carry } else { 0 };
                let r = a.wrapping_sub(v).wrapping_sub(c);
                self.set_flags(
                    r == 0,
                    true,
                    a & 15 < (v & 15) + c,
                    u16::from(a) < u16::from(v) + u16::from(c),
                );
                if w != 7 {
                    self.a = r;
                }
            }
            4 => {
                self.a &= v;
                self.set_flags(self.a == 0, false, true, false);
            }
            w => {
                self.a = if w == 5 { a ^ v } else { a | v };
                self.set_flags(self.a == 0, false, false, false);
            }
        }
    }

    /// The eight rotations and shifts behind `$CB`.
    fn shift(&mut self, what: u8, v: u8) -> u8 {
        let carry = u8::from(self.flag(C));
        let (r, out) = match what & 7 {
            0 => (v.rotate_left(1), v >> 7),
            1 => (v.rotate_right(1), v & 1),
            2 => (v << 1 | carry, v >> 7),
            3 => (v >> 1 | carry << 7, v & 1),
            4 => (v << 1, v >> 7),
            5 => (v >> 1 | v & 0x80, v & 1),
            6 => (v.rotate_left(4), 0),
            _ => (v >> 1, v & 1),
        };
        self.set_flags(r == 0, false, false, out != 0);
        r
    }

    /// `SP + e`: the flags are those of adding the low bytes.
    fn sp_plus(&mut self, bus: &mut impl Bus) -> u16 {
        let e = self.imm(bus);
        let low = self.sp as u8;
        self.set_flags(
            false,
            false,
            (low & 15) + (e & 15) > 15,
            low.checked_add(e).is_none(),
        );
        self.sp.wrapping_add_signed(i16::from(e as i8))
    }

    fn execute(&mut self, op: u8, bus: &mut impl Bus) {
        match op {
            0x00 => {}
            0x10 => {
                // the byte behind it is skipped
                self.pc = self.pc.wrapping_add(1);
                bus.idle();
                if !bus.stop() {
                    self.mode = Mode::Stop;
                }
            }
            0x76 => {
                if !self.ime && bus.pending() != 0 {
                    self.halt_bug = true;
                } else {
                    self.mode = Mode::Halt;
                }
            }
            0x01 | 0x11 | 0x21 | 0x31 => {
                let v = self.imm16(bus);
                self.set_pair(op >> 4, v);
            }
            0x02 | 0x12 => bus.write(self.pair(op >> 4), self.a),
            0x0A | 0x1A => self.a = bus.read(self.pair(op >> 4)),
            0x22 | 0x32 | 0x2A | 0x3A => {
                let hl = self.hl();
                if op & 8 == 0 {
                    bus.write(hl, self.a);
                } else {
                    self.a = bus.read(hl);
                }
                self.set_hl(if op & 0x10 == 0 {
                    hl.wrapping_add(1)
                } else {
                    hl.wrapping_sub(1)
                });
            }
            0x03 | 0x13 | 0x23 | 0x33 | 0x0B | 0x1B | 0x2B | 0x3B => {
                let v = self.pair(op >> 4);
                self.set_pair(
                    op >> 4,
                    if op & 8 == 0 {
                        v.wrapping_add(1)
                    } else {
                        v.wrapping_sub(1)
                    },
                );
                bus.idle();
            }
            0x09 | 0x19 | 0x29 | 0x39 => {
                let (hl, v) = (self.hl(), self.pair(op >> 4));
                let (r, carry) = hl.overflowing_add(v);
                self.set_flags(
                    self.flag(Z),
                    false,
                    (hl & 0xFFF) + (v & 0xFFF) > 0xFFF,
                    carry,
                );
                self.set_hl(r);
                bus.idle();
            }
            0x08 => {
                let at = self.imm16(bus);
                let [low, high] = self.sp.to_le_bytes();
                bus.write(at, low);
                bus.write(at.wrapping_add(1), high);
            }
            0x07 | 0x0F | 0x17 | 0x1F => {
                self.a = self.shift(op >> 3, self.a);
                self.f &= !Z;
            }
            0x18 | 0x20 | 0x28 | 0x30 | 0x38 => {
                let e = self.imm(bus) as i8;
                if op == 0x18 || self.condition(op) {
                    self.pc = self.pc.wrapping_add_signed(e.into());
                    bus.idle();
                }
            }
            0x27 => {
                let mut fix = 0;
                let mut carry = self.flag(C);
                if self.flag(H) || !self.flag(N) && self.a & 15 > 9 {
                    fix = 0x06;
                }
                if carry || !self.flag(N) && self.a > 0x99 {
                    fix |= 0x60;
                    carry = true;
                }
                self.a = if self.flag(N) {
                    self.a.wrapping_sub(fix)
                } else {
                    self.a.wrapping_add(fix)
                };
                self.set_flags(self.a == 0, self.flag(N), false, carry);
            }
            0x2F => {
                self.a = !self.a;
                self.f |= N | H;
            }
            0x37 => self.f = self.f & Z | C,
            0x3F => self.f = self.f & Z | (self.f ^ C) & C,
            0x04..=0x3F if op & 7 == 4 => {
                let v = self.get(op >> 3, bus).wrapping_add(1);
                self.set_flags(v == 0, false, v & 15 == 0, self.flag(C));
                self.put(op >> 3, v, bus);
            }
            0x05..=0x3F if op & 7 == 5 => {
                let v = self.get(op >> 3, bus).wrapping_sub(1);
                self.set_flags(v == 0, true, v & 15 == 15, self.flag(C));
                self.put(op >> 3, v, bus);
            }
            // only the column of `LD r,n` is left
            0x06..=0x3F => {
                let v = self.imm(bus);
                self.put(op >> 3, v, bus);
            }
            0x40..=0x7F => {
                let v = self.get(op, bus);
                self.put(op >> 3, v, bus);
            }
            0x80..=0xBF => {
                let v = self.get(op, bus);
                self.alu(op >> 3, v);
            }
            0xC0 | 0xC8 | 0xD0 | 0xD8 => {
                bus.idle();
                if self.condition(op) {
                    self.pc = self.pop(bus);
                    bus.idle();
                }
            }
            0xC9 | 0xD9 => {
                self.pc = self.pop(bus);
                bus.idle();
                self.ime |= op == 0xD9;
            }
            0xC1 | 0xD1 | 0xE1 => {
                let v = self.pop(bus);
                self.set_pair(op >> 4, v);
            }
            0xF1 => {
                let [a, f] = self.pop(bus).to_be_bytes();
                (self.a, self.f) = (a, f & 0xF0);
            }
            0xC5 | 0xD5 | 0xE5 => self.push(self.pair(op >> 4), bus),
            0xF5 => self.push(self.af(), bus),
            0xC2 | 0xCA | 0xD2 | 0xDA | 0xC3 => {
                let to = self.imm16(bus);
                if op == 0xC3 || self.condition(op) {
                    self.pc = to;
                    bus.idle();
                }
            }
            0xE9 => self.pc = self.hl(),
            0xC4 | 0xCC | 0xD4 | 0xDC | 0xCD => {
                let to = self.imm16(bus);
                if op == 0xCD || self.condition(op) {
                    self.push(self.pc, bus);
                    self.pc = to;
                }
            }
            0xCB => {
                let op = self.imm(bus);
                let v = self.get(op, bus);
                let bit = 1 << (op >> 3 & 7);
                let r = match op >> 6 {
                    0 => self.shift(op >> 3, v),
                    1 => return self.set_flags(v & bit == 0, false, true, self.flag(C)),
                    2 => v & !bit,
                    _ => v | bit,
                };
                self.put(op, r, bus);
            }
            0xE0 | 0xF0 | 0xE2 | 0xF2 => {
                let low = if op & 2 == 0 { self.imm(bus) } else { self.c };
                let at = 0xFF00 | u16::from(low);
                if op & 0x10 == 0 {
                    bus.write(at, self.a);
                } else {
                    self.a = bus.read(at);
                }
            }
            0xEA => {
                let at = self.imm16(bus);
                bus.write(at, self.a);
            }
            0xFA => {
                let at = self.imm16(bus);
                self.a = bus.read(at);
            }
            0xE8 => {
                self.sp = self.sp_plus(bus);
                bus.idle();
                bus.idle();
            }
            0xF8 => {
                let v = self.sp_plus(bus);
                self.set_hl(v);
                bus.idle();
            }
            0xF9 => {
                self.sp = self.hl();
                bus.idle();
            }
            0xF3 => self.ime = false,
            0xFB => self.ei_pending = !self.ime,
            _ if op & 7 == 6 => {
                let v = self.imm(bus);
                self.alu(op >> 3, v);
            }
            _ if op & 7 == 7 => {
                self.push(self.pc, bus);
                self.pc = u16::from(op & 0x38);
            }
            _ => self.mode = Mode::Locked,
        }
    }

    /// The registers by name, for a debugger.
    pub fn registers(&self) -> Vec<(&'static str, u64)> {
        vec![
            ("AF", self.af().into()),
            ("BC", self.bc().into()),
            ("DE", self.de().into()),
            ("HL", self.hl().into()),
            ("SP", self.sp.into()),
            ("PC", self.pc.into()),
            ("IME", self.ime.into()),
        ]
    }

    pub fn set_register(&mut self, name: &str, value: u64) -> Result<(), String> {
        let v = value as u16;
        match name.trim().to_ascii_uppercase().as_str() {
            "AF" => [self.a, self.f] = (v & 0xFFF0).to_be_bytes(),
            "BC" => self.set_pair(0, v),
            "DE" => self.set_pair(1, v),
            "HL" => self.set_pair(2, v),
            "SP" => self.sp = v,
            "PC" => self.pc = v,
            "IME" => self.ime = v != 0,
            "A" => self.a = v as u8,
            "F" => self.f = v as u8 & 0xF0,
            "B" => self.b = v as u8,
            "C" => self.c = v as u8,
            "D" => self.d = v as u8,
            "E" => self.e = v as u8,
            "H" => self.h = v as u8,
            "L" => self.l = v as u8,
            _ => return Err(format!("unknown register \"{name}\"")),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
