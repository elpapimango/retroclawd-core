//! The instruction set (the Programming Manual's section 6), with the issue cycles of its section 8.

use crate::cpu::{Bus, Cpu, Fault, Size};
use Size::{Byte, Long, Word};

/// Cycles from the issue of a multiplication to its result in MACH/MACL (figures 8.24-8.40).
const MULS_READY: u64 = 3;
const MUL_READY: u64 = 4;
const MACW_READY: u64 = 4;
const MACL_READY: u64 = 6;

fn n(op: u16) -> usize {
    (op >> 8 & 15) as usize
}

fn m(op: u16) -> usize {
    (op >> 4 & 15) as usize
}

fn sx8(v: u32) -> u32 {
    v as i8 as u32
}

fn sx16(v: u32) -> u32 {
    v as i16 as u32
}

/// Whether the instruction reads the register (for the wait after a load).
fn reads(op: u16, r: u8) -> bool {
    let r = usize::from(r);
    let rn = n(op) == r;
    let rm = m(op) == r;
    let r0 = r == 0;
    match op >> 12 {
        0x0 => match op & 15 {
            4..=6 => rn || rm || r0,
            7 | 15 => rn || rm,
            12..=14 => rm || r0,
            3 => rn,
            _ => false,
        },
        0x1..=0x3 => rn || rm,
        0x4 if op & 15 == 15 => rn || rm,
        0x4 | 0x7 => rn,
        0x5 | 0x6 => rm,
        0x8 => match op >> 8 & 15 {
            0 | 1 => rm || r0,
            4 | 5 => rm,
            8 => r0,
            _ => false,
        },
        0xC => matches!(op >> 8 & 15, 0..=2 | 8..=15) && r0,
        _ => false,
    }
}

/// Branches and the instructions that cannot stand in a delay slot (section 4.6.3).
fn illegal_in_slot(op: u16) -> bool {
    match op >> 12 {
        0x0 => matches!(op & 0xFF, 0x03 | 0x23 | 0x0B | 0x2B),
        0x4 => matches!(op & 0xFF, 0x0B | 0x2B),
        0x8 => matches!(op >> 8 & 15, 9 | 11 | 13 | 15),
        0xA | 0xB => true,
        0xC => op >> 8 & 15 == 3,
        _ => false,
    }
}

impl Cpu {
    /// Runs the instruction that was fetched from `at`; `pc` already points after it.
    #[inline]
    pub(crate) fn run(&mut self, bus: &mut impl Bus, op: u16, at: u32) {
        if self.load_reg != 0xFF {
            if reads(op, self.load_reg) {
                self.t += 1;
            }
            self.load_reg = 0xFF;
        }
        self.contend = u64::from(at >> 1 & 1);
        self.t += 1;
        self.execute(bus, op);
        self.contend = 0;
    }

    /// A delayed branch: the instruction after it runs first, with PC already at the target.
    fn branch(&mut self, bus: &mut impl Bus, target: u32, extra: u64) {
        self.t += extra;
        let at = self.pc;
        let op = self.fetch(bus, at);
        if self.fault != Fault::None {
            return;
        }
        self.pc = target;
        if illegal_in_slot(op) {
            self.fault = Fault::SlotIllegal;
            return;
        }
        self.run(bus, op, at);
        if self.fault == Fault::Illegal {
            self.fault = Fault::SlotIllegal;
        }
        if self.fault == Fault::None {
            self.go(target);
        }
    }

    /// `DT Rn; BF` with nothing but NOPs between only lets time go by: as many turns as fit before the machine next needs
    /// this CPU are taken at once. `words` before the branch make the loop.
    fn delay_loop(&mut self, bus: &mut impl Bus, target: u32, words: u32) {
        let until = bus.alone_until();
        if until <= self.t || !self.is_quiet() || target >> 29 != 0 {
            return;
        }
        let mut counter = None;
        for i in 0..=words {
            let addr = target + 2 * i;
            // all of it has to come from the cache, or the fetches would be seen outside
            let Some(long) = self.cache.peek(addr) else {
                return;
            };
            let op = (long >> (if addr & 2 == 0 { 16 } else { 0 })) as u16;
            match op {
                _ if i == words => {}
                0x0009 => {}
                _ if op & 0xF0FF == 0x4010 && counter.is_none() => counter = Some(n(op)),
                _ => return,
            }
        }
        if let Some(r) = counter {
            // one cycle for each instruction and two more for the branch
            let turn = u64::from(words) + 3;
            let turns = u64::from(self.r[r].wrapping_sub(1)).min((until - self.t) / turn);
            self.r[r] = self.r[r].wrapping_sub(turns as u32);
            self.t += turns * turn;
        }
    }

    fn load(&mut self, bus: &mut impl Bus, addr: u32, size: Size, reg: usize) {
        let v = self.read(bus, addr, size);
        self.r[reg] = match size {
            Byte => sx8(v),
            Word => sx16(v),
            Long => v,
        };
        self.load_reg = reg as u8;
    }

    /// The multiplier's registers are read once its result is there.
    fn mac_wait(&mut self) {
        self.t = self.t.max(self.mac_ready);
    }

    /// Reads the operands of a multiply-accumulate: `@Rn+` first, then `@Rm+`.
    fn mac_operands(&mut self, bus: &mut impl Bus, op: u16, size: Size) -> (u32, u32) {
        let (n, m) = (n(op), m(op));
        let a = self.read(bus, self.r[n], size);
        self.r[n] = self.r[n].wrapping_add(size.bytes());
        let b = self.read(bus, self.r[m], size);
        self.r[m] = self.r[m].wrapping_add(size.bytes());
        (a, b)
    }

    fn mac(&self) -> i64 {
        (u64::from(self.mach) << 32 | u64::from(self.macl)) as i64
    }

    fn set_mac(&mut self, v: i64) {
        self.mach = (v >> 32) as u32;
        self.macl = v as u32;
    }

    fn mac_w(&mut self, bus: &mut impl Bus, op: u16) {
        let (a, b) = self.mac_operands(bus, op, Word);
        let product = i64::from(a as i16) * i64::from(b as i16);
        if self.s {
            // saturates in MACL alone; an overflow shows in MACH's lowest bit
            let sum = i64::from(self.macl as i32) + product;
            let fits = i32::try_from(sum);
            if fits.is_err() {
                self.mach |= 1;
            }
            self.macl = fits.unwrap_or(if sum < 0 { i32::MIN } else { i32::MAX }) as u32;
        } else {
            self.set_mac(self.mac().wrapping_add(product));
        }
        self.t = (self.t + 1).max(self.mac_ready.saturating_sub(2));
        self.mac_ready = self.t + MACW_READY - 2;
    }

    fn mac_l(&mut self, bus: &mut impl Bus, op: u16) {
        let (a, b) = self.mac_operands(bus, op, Long);
        let product = i64::from(a as i32) * i64::from(b as i32);
        if self.s {
            // 48 bits, the accumulator's upper 16 not taken part
            let acc = self.mac() << 16 >> 16;
            let sum = i128::from(acc) + i128::from(product);
            const TOP: i128 = (1 << 47) - 1;
            self.set_mac(sum.clamp(-TOP - 1, TOP) as i64);
        } else {
            self.set_mac(self.mac().wrapping_add(product));
        }
        self.t = (self.t + 1).max(self.mac_ready.saturating_sub(2));
        self.mac_ready = self.t + MACL_READY - 2;
    }

    fn div1(&mut self, n: usize, m: usize) {
        let old_q = self.q;
        let (rn, rm) = (self.r[n], self.r[m]);
        let shifted = rn << 1 | u32::from(self.t_bit);
        // with one register for both, the divisor is read after the shift
        let rm = if n == m { shifted } else { rm };
        let (v, carry) = if old_q == self.m {
            shifted.overflowing_sub(rm)
        } else {
            shifted.overflowing_add(rm)
        };
        self.r[n] = v;
        self.q = (rn >> 31 != 0) ^ carry ^ self.m;
        self.t_bit = self.q == self.m;
    }

    fn gbr_logic(&mut self, bus: &mut impl Bus, f: impl Fn(u32) -> u32) {
        let a = self.gbr.wrapping_add(self.r[0]);
        let v = self.read(bus, a, Byte);
        self.t += 1;
        self.write(bus, a, Byte, f(v));
        self.t += 1;
    }

    fn push(&mut self, bus: &mut impl Bus, n: usize, v: u32) {
        let a = self.r[n].wrapping_sub(4);
        self.r[n] = a;
        self.write(bus, a, Long, v);
    }

    fn pop(&mut self, bus: &mut impl Bus, n: usize) -> u32 {
        let v = self.read(bus, self.r[n], Long);
        self.r[n] = self.r[n].wrapping_add(4);
        v
    }

    fn illegal(&mut self) {
        self.fault = Fault::Illegal;
    }

    #[inline]
    fn execute(&mut self, bus: &mut impl Bus, op: u16) {
        let (n, m) = (n(op), m(op));
        let (rn, rm) = (self.r[n], self.r[m]);
        let low = u32::from(op & 15);
        let byte = u32::from(op & 0xFF);
        match op >> 12 {
            0x0 => self.group0(bus, op),
            0x1 => self.write(bus, rn.wrapping_add(low * 4), Long, rm),
            0x2 => match op & 15 {
                0x0 => self.write(bus, rn, Byte, rm),
                0x1 => self.write(bus, rn, Word, rm),
                0x2 => self.write(bus, rn, Long, rm),
                0x4 => {
                    self.r[n] = rn.wrapping_sub(1);
                    self.write(bus, self.r[n], Byte, rm);
                }
                0x5 => {
                    self.r[n] = rn.wrapping_sub(2);
                    self.write(bus, self.r[n], Word, rm);
                }
                0x6 => self.push(bus, n, rm),
                0x7 => {
                    self.q = rn >> 31 != 0;
                    self.m = rm >> 31 != 0;
                    self.t_bit = self.q != self.m;
                }
                0x8 => self.t_bit = rn & rm == 0,
                0x9 => self.r[n] = rn & rm,
                0xA => self.r[n] = rn ^ rm,
                0xB => self.r[n] = rn | rm,
                0xC => {
                    let x = rn ^ rm;
                    self.t_bit = x.to_be_bytes().contains(&0);
                }
                0xD => self.r[n] = rn >> 16 | rm << 16,
                0xE | 0xF => {
                    self.macl = if op & 15 == 0xE {
                        (rn & 0xFFFF) * (rm & 0xFFFF)
                    } else {
                        sx16(rn).wrapping_mul(sx16(rm))
                    };
                    self.multiplied(MULS_READY);
                }
                _ => self.illegal(),
            },
            0x3 => match op & 15 {
                0x0 => self.t_bit = rn == rm,
                0x2 => self.t_bit = rn >= rm,
                0x3 => self.t_bit = rn as i32 >= rm as i32,
                0x4 => self.div1(n, m),
                0x5 => {
                    let v = u64::from(rn) * u64::from(rm);
                    self.t += 1;
                    self.set_mac(v as i64);
                    self.multiplied(MUL_READY - 1);
                }
                0x6 => self.t_bit = rn > rm,
                0x7 => self.t_bit = rn as i32 > rm as i32,
                0x8 => self.r[n] = rn.wrapping_sub(rm),
                0xA => {
                    let (a, b1) = rn.overflowing_sub(rm);
                    let (v, b2) = a.overflowing_sub(self.t_bit.into());
                    self.r[n] = v;
                    self.t_bit = b1 | b2;
                }
                0xB => {
                    let (v, over) = (rn as i32).overflowing_sub(rm as i32);
                    self.r[n] = v as u32;
                    self.t_bit = over;
                }
                0xC => self.r[n] = rn.wrapping_add(rm),
                0xD => {
                    let v = i64::from(rn as i32) * i64::from(rm as i32);
                    self.t += 1;
                    self.set_mac(v);
                    self.multiplied(MUL_READY - 1);
                }
                0xE => {
                    let (a, c1) = rn.overflowing_add(rm);
                    let (v, c2) = a.overflowing_add(self.t_bit.into());
                    self.r[n] = v;
                    self.t_bit = c1 | c2;
                }
                0xF => {
                    let (v, over) = (rn as i32).overflowing_add(rm as i32);
                    self.r[n] = v as u32;
                    self.t_bit = over;
                }
                _ => self.illegal(),
            },
            0x4 => self.group4(bus, op),
            0x5 => self.load(bus, rm.wrapping_add(low * 4), Long, n),
            0x6 => match op & 15 {
                0x0 => self.load(bus, rm, Byte, n),
                0x1 => self.load(bus, rm, Word, n),
                0x2 => self.load(bus, rm, Long, n),
                0x3 => self.r[n] = rm,
                0x4..=0x6 => {
                    let size = [Byte, Word, Long][usize::from(op & 3)];
                    // with one register for both, the loaded value stays
                    self.r[m] = rm.wrapping_add(size.bytes());
                    self.load(bus, rm, size, n);
                }
                0x7 => self.r[n] = !rm,
                0x8 => self.r[n] = rm & 0xFFFF_0000 | rm >> 8 & 0xFF | (rm & 0xFF) << 8,
                0x9 => self.r[n] = rm.rotate_left(16),
                0xA => {
                    let (a, b1) = 0u32.overflowing_sub(rm);
                    let (v, b2) = a.overflowing_sub(self.t_bit.into());
                    self.r[n] = v;
                    self.t_bit = b1 | b2;
                }
                0xB => self.r[n] = rm.wrapping_neg(),
                0xC => self.r[n] = rm & 0xFF,
                0xD => self.r[n] = rm & 0xFFFF,
                0xE => self.r[n] = sx8(rm),
                _ => self.r[n] = sx16(rm),
            },
            0x7 => self.r[n] = rn.wrapping_add(sx8(byte)),
            0x8 => self.group8(bus, op),
            0x9 => self.load(bus, self.pc.wrapping_add(2 + byte * 2), Word, n),
            0xA | 0xB => {
                let disp = ((u32::from(op) << 20) as i32 >> 19) as u32;
                if op >> 12 == 0xB {
                    self.pr = self.pc.wrapping_add(2);
                }
                self.branch(bus, self.pc.wrapping_add(2).wrapping_add(disp), 1);
            }
            0xC => self.group_c(bus, op),
            0xD => {
                let a = (self.pc.wrapping_add(2) & !3).wrapping_add(byte * 4);
                self.load(bus, a, Long, n);
            }
            0xE => self.r[n] = sx8(byte),
            _ => self.illegal(),
        }
    }

    /// The multiplier starts once the one before is done.
    fn multiplied(&mut self, ready: u64) {
        self.t = self.t.max(self.mac_ready.saturating_sub(2));
        self.mac_ready = self.t + ready - 1;
    }

    fn group0(&mut self, bus: &mut impl Bus, op: u16) {
        let (n, m) = (n(op), m(op));
        let (rn, rm, r0) = (self.r[n], self.r[m], self.r[0]);
        match op & 15 {
            0x2 => {
                self.r[n] = match m {
                    0 => self.sr(),
                    1 => self.gbr,
                    2 => self.vbr,
                    _ => return self.illegal(),
                };
                self.inhibit = true;
            }
            0x3 if m == 0 || m == 2 => {
                if m == 0 {
                    self.pr = self.pc.wrapping_add(2);
                }
                self.branch(bus, self.pc.wrapping_add(2).wrapping_add(rn), 1);
            }
            0x4 => self.write(bus, rn.wrapping_add(r0), Byte, rm),
            0x5 => self.write(bus, rn.wrapping_add(r0), Word, rm),
            0x6 => self.write(bus, rn.wrapping_add(r0), Long, rm),
            0x7 => {
                self.t += 1;
                self.macl = rn.wrapping_mul(rm);
                self.multiplied(MUL_READY - 1);
            }
            0x8 if n == 0 => match m {
                0 => self.t_bit = false,
                1 => self.t_bit = true,
                2 => {
                    self.mac_wait();
                    self.set_mac(0);
                }
                _ => self.illegal(),
            },
            0x9 => match m {
                0 if n == 0 => {}
                1 if n == 0 => {
                    self.t_bit = false;
                    self.q = false;
                    self.m = false;
                }
                2 => self.r[n] = self.t_bit.into(),
                _ => self.illegal(),
            },
            0xA => {
                self.r[n] = match m {
                    0 | 1 => {
                        self.mac_wait();
                        if m == 0 { self.mach } else { self.macl }
                    }
                    2 => self.pr,
                    _ => return self.illegal(),
                };
                self.inhibit = true;
            }
            0xB if n == 0 => match m {
                0 => self.branch(bus, self.pr, 1),
                1 => {
                    self.t += 2;
                    self.sleeping = true;
                }
                2 => {
                    let pc = self.pop(bus, 15);
                    let sr = self.pop(bus, 15);
                    if self.fault == Fault::None {
                        self.set_sr(sr);
                        self.branch(bus, pc, 1);
                    }
                }
                _ => self.illegal(),
            },
            0xC => self.load(bus, rm.wrapping_add(r0), Byte, n),
            0xD => self.load(bus, rm.wrapping_add(r0), Word, n),
            0xE => self.load(bus, rm.wrapping_add(r0), Long, n),
            0xF => self.mac_l(bus, op),
            _ => self.illegal(),
        }
    }

    fn group4(&mut self, bus: &mut impl Bus, op: u16) {
        if op & 15 == 15 {
            return self.mac_w(bus, op);
        }
        let n = n(op);
        let rn = self.r[n];
        match op & 0xFF {
            0x00 | 0x20 => {
                self.t_bit = rn >> 31 != 0;
                self.r[n] = rn << 1;
            }
            0x01 => {
                self.t_bit = rn & 1 != 0;
                self.r[n] = rn >> 1;
            }
            0x21 => {
                self.t_bit = rn & 1 != 0;
                self.r[n] = (rn as i32 >> 1) as u32;
            }
            0x04 => {
                self.t_bit = rn >> 31 != 0;
                self.r[n] = rn.rotate_left(1);
            }
            0x05 => {
                self.t_bit = rn & 1 != 0;
                self.r[n] = rn.rotate_right(1);
            }
            0x24 => {
                self.r[n] = rn << 1 | u32::from(self.t_bit);
                self.t_bit = rn >> 31 != 0;
            }
            0x25 => {
                self.r[n] = rn >> 1 | u32::from(self.t_bit) << 31;
                self.t_bit = rn & 1 != 0;
            }
            0x08 => self.r[n] = rn << 2,
            0x18 => self.r[n] = rn << 8,
            0x28 => self.r[n] = rn << 16,
            0x09 => self.r[n] = rn >> 2,
            0x19 => self.r[n] = rn >> 8,
            0x29 => self.r[n] = rn >> 16,
            0x10 => {
                self.r[n] = rn.wrapping_sub(1);
                self.t_bit = self.r[n] == 0;
            }
            0x11 => self.t_bit = rn as i32 >= 0,
            0x15 => self.t_bit = rn as i32 > 0,
            // STS.L and STC.L
            0x02 | 0x12 | 0x22 => {
                if op & 0x20 == 0 {
                    self.mac_wait();
                }
                let v = [self.mach, self.macl, self.pr][usize::from(op >> 4 & 3)];
                self.push(bus, n, v);
                self.inhibit = true;
            }
            0x03 | 0x13 | 0x23 => {
                let v = [self.sr(), self.gbr, self.vbr][usize::from(op >> 4 & 3)];
                self.push(bus, n, v);
                self.t += 1;
                self.inhibit = true;
            }
            // LDS.L and LDC.L
            0x06 | 0x16 | 0x26 => {
                let v = self.pop(bus, n);
                self.load_system(op, v);
            }
            0x07 | 0x17 | 0x27 => {
                let v = self.pop(bus, n);
                self.t += 2;
                self.load_control(op, v);
            }
            0x0A | 0x1A | 0x2A => self.load_system(op, rn),
            0x0E | 0x1E | 0x2E => self.load_control(op, rn),
            0x0B | 0x2B => {
                if op & 0x20 == 0 {
                    self.pr = self.pc.wrapping_add(2);
                }
                self.branch(bus, rn, 1);
            }
            0x1B => {
                let v = self.read_through(bus, rn);
                self.t += 2;
                self.t_bit = v == 0;
                self.write(bus, rn, Byte, v | 0x80);
                self.t += 1;
            }
            _ => self.illegal(),
        }
    }

    fn load_system(&mut self, op: u16, v: u32) {
        match op >> 4 & 3 {
            0 => {
                self.mac_wait();
                self.mach = v;
            }
            1 => {
                self.mac_wait();
                self.macl = v;
            }
            _ => self.pr = v,
        }
        self.inhibit = true;
    }

    fn load_control(&mut self, op: u16, v: u32) {
        match op >> 4 & 3 {
            0 => self.set_sr(v),
            1 => self.gbr = v,
            _ => self.vbr = v,
        }
        self.inhibit = true;
    }

    fn group8(&mut self, bus: &mut impl Bus, op: u16) {
        let rm = self.r[m(op)];
        let low = u32::from(op & 15);
        let byte = u32::from(op & 0xFF);
        match op >> 8 & 15 {
            0x0 => self.write(bus, rm.wrapping_add(low), Byte, self.r[0]),
            0x1 => self.write(bus, rm.wrapping_add(low * 2), Word, self.r[0]),
            0x4 => self.load(bus, rm.wrapping_add(low), Byte, 0),
            0x5 => self.load(bus, rm.wrapping_add(low * 2), Word, 0),
            0x8 => self.t_bit = self.r[0] == sx8(byte),
            c @ (0x9 | 0xB | 0xD | 0xF) => {
                if self.t_bit == (c & 2 == 0) {
                    let target = self.pc.wrapping_add(2).wrapping_add(sx8(byte) << 1);
                    if c & 4 == 0 {
                        self.t += 2;
                        self.go(target);
                        if (0xFB..=0xFD).contains(&byte) && c == 0xB {
                            self.delay_loop(bus, target, 0xFE - byte);
                        }
                    } else {
                        self.branch(bus, target, 1);
                    }
                } else if c & 4 != 0 {
                    // no slot then, but still no interrupt right after the branch
                    self.inhibit = true;
                }
            }
            _ => self.illegal(),
        }
    }

    fn group_c(&mut self, bus: &mut impl Bus, op: u16) {
        let imm = u32::from(op & 0xFF);
        let g = self.gbr;
        match op >> 8 & 15 {
            0x0 => self.write(bus, g.wrapping_add(imm), Byte, self.r[0]),
            0x1 => self.write(bus, g.wrapping_add(imm * 2), Word, self.r[0]),
            0x2 => self.write(bus, g.wrapping_add(imm * 4), Long, self.r[0]),
            0x3 => {
                self.exception(bus, imm, self.pc);
            }
            0x4 => self.load(bus, g.wrapping_add(imm), Byte, 0),
            0x5 => self.load(bus, g.wrapping_add(imm * 2), Word, 0),
            0x6 => self.load(bus, g.wrapping_add(imm * 4), Long, 0),
            0x7 => self.r[0] = (self.pc.wrapping_add(2) & !3).wrapping_add(imm * 4),
            0x8 => self.t_bit = self.r[0] & imm == 0,
            0x9 => self.r[0] &= imm,
            0xA => self.r[0] ^= imm,
            0xB => self.r[0] |= imm,
            0xC => {
                let v = self.read(bus, g.wrapping_add(self.r[0]), Byte);
                self.t += 2;
                self.t_bit = v & imm == 0;
            }
            0xD => self.gbr_logic(bus, |v| v & imm),
            0xE => self.gbr_logic(bus, |v| v ^ imm),
            _ => self.gbr_logic(bus, |v| v | imm),
        }
    }
}
