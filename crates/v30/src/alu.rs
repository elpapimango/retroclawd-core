//! Arithmetic and its flags.

use crate::cpu::Cpu;

#[inline]
fn msb(wide: bool) -> u32 {
    if wide { 0x8000 } else { 0x80 }
}

#[inline]
pub(crate) fn mask(wide: bool) -> u32 {
    if wide { 0xFFFF } else { 0xFF }
}

impl Cpu {
    /// Sign, zero and parity of a result.
    #[inline]
    pub(crate) fn result_flags(&mut self, value: u32, wide: bool) {
        self.sign = value & msb(wide) != 0;
        self.zero = value & mask(wide) == 0;
        self.parity = value as u8;
    }

    #[inline]
    pub(crate) fn add(&mut self, a: u32, b: u32, carry: bool, wide: bool) -> u32 {
        let sum = a + b + u32::from(carry);
        self.carry = sum > mask(wide);
        self.aux = (a ^ b ^ sum) & 0x10 != 0;
        self.overflow = (sum ^ a) & (sum ^ b) & msb(wide) != 0;
        self.result_flags(sum, wide);
        sum & mask(wide)
    }

    #[inline]
    pub(crate) fn sub(&mut self, a: u32, b: u32, borrow: bool, wide: bool) -> u32 {
        let difference = a.wrapping_sub(b).wrapping_sub(u32::from(borrow));
        self.carry = difference > mask(wide);
        self.aux = (a ^ b ^ difference) & 0x10 != 0;
        self.overflow = (a ^ b) & (a ^ difference) & msb(wide) != 0;
        self.result_flags(difference, wide);
        difference & mask(wide)
    }

    #[inline]
    pub(crate) fn logic(&mut self, value: u32, wide: bool) -> u32 {
        self.carry = false;
        self.aux = false;
        self.overflow = false;
        self.result_flags(value, wide);
        value
    }

    /// The eight operations of the opcodes below `40` and `80` to `83`, in their order. `CMP` gives back `a`.
    #[inline]
    pub(crate) fn alu(&mut self, operation: u8, a: u32, b: u32, wide: bool) -> u32 {
        match operation & 7 {
            0 => self.add(a, b, false, wide),
            1 => self.logic(a | b, wide),
            2 => self.add(a, b, self.carry, wide),
            3 => self.sub(a, b, self.carry, wide),
            4 => self.logic(a & b, wide),
            5 => self.sub(a, b, false, wide),
            6 => self.logic(a ^ b, wide),
            _ => {
                self.sub(a, b, false, wide);
                a
            }
        }
    }

    pub(crate) fn increment(&mut self, a: u32, wide: bool) -> u32 {
        let carry = self.carry;
        let v = self.add(a, 1, false, wide);
        self.carry = carry;
        v
    }

    pub(crate) fn decrement(&mut self, a: u32, wide: bool) -> u32 {
        let carry = self.carry;
        let v = self.sub(a, 1, false, wide);
        self.carry = carry;
        v
    }

    /// The rotations and shifts, `count` (not 0) times.
    pub(crate) fn shift(&mut self, operation: u8, value: u32, count: u8, wide: bool) -> u32 {
        let (top, all) = (msb(wide), mask(wide));
        let mut v = value;
        for _ in 0..count {
            let before = v;
            match operation & 7 {
                0 => {
                    self.carry = v & top != 0;
                    v = v << 1 & all | u32::from(self.carry);
                }
                1 => {
                    self.carry = v & 1 != 0;
                    v = v >> 1 | if self.carry { top } else { 0 };
                }
                2 => {
                    let low = u32::from(self.carry);
                    self.carry = v & top != 0;
                    v = v << 1 & all | low;
                }
                3 => {
                    let high = if self.carry { top } else { 0 };
                    self.carry = v & 1 != 0;
                    v = v >> 1 | high;
                }
                4 | 6 => {
                    self.carry = v & top != 0;
                    v = v << 1 & all;
                }
                5 => {
                    self.carry = v & 1 != 0;
                    v >>= 1;
                }
                _ => {
                    self.carry = v & 1 != 0;
                    v = v >> 1 | v & top;
                }
            }
            self.overflow = (before ^ v) & top != 0;
        }
        if operation & 7 >= 4 {
            self.aux = false;
            self.result_flags(v, wide);
        }
        v
    }

    /// `ADJ4A` and `ADJ4S`: a byte made two decimal digits after an addition or a subtraction.
    pub(crate) fn decimal_adjust(&mut self, value: u8, subtract: bool) -> u8 {
        // with a half carry the high digit is looked at as it is, not as the low one will change it
        let high = value > if self.aux { 0x9F } else { 0x99 };
        self.aux |= value & 0xF > 9;
        self.carry |= high;
        let by = if self.aux { 6 } else { 0 } + if self.carry { 0x60 } else { 0 };
        let v = if subtract {
            value.wrapping_sub(by)
        } else {
            value.wrapping_add(by)
        };
        self.overflow = (value ^ v) & if subtract { value } else { v } & 0x80 != 0;
        self.result_flags(u32::from(v), false);
        v
    }

    /// `ADJBA` and `ADJBS`: the digit in AL and the ones in AH.
    pub(crate) fn unpacked_adjust(&mut self, subtract: bool) {
        let (al, mut ah) = (u32::from(self.byte(0)), self.byte(4));
        let adjust = self.aux || al & 0xF > 9;
        let by = if adjust { 6 } else { 0 };
        let al = if subtract {
            ah = ah.wrapping_sub(u8::from(adjust));
            self.sub(al, by, false, false)
        } else {
            ah = ah.wrapping_add(u8::from(adjust));
            self.add(al, by, false, false)
        };
        self.aux = adjust;
        self.carry = adjust;
        self.set_byte(0, al as u8 & 0xF);
        self.set_byte(4, ah);
    }
}
