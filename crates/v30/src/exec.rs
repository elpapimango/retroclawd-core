//! The instructions.
//!
//! Clocks are NEC's counts for the V30. `memory(odd, even)` is the pair for an operand at an odd and at an even address.

use crate::alu::mask;
use crate::cpu::*;

/// The operand a ModR/M byte names.
#[derive(Clone, Copy)]
enum Place {
    Register(usize),
    Memory { segment: usize, offset: u16 },
}

/// A decoded ModR/M byte: the register field and the other operand.
#[derive(Clone, Copy)]
struct Operands {
    reg: usize,
    place: Place,
}

impl Operands {
    /// The clocks of a form: `register` between registers, else the pair for memory.
    #[inline]
    fn clocks(&self, register: i32, odd: i32, even: i32) -> i32 {
        match self.place {
            Place::Register(_) => register,
            Place::Memory { offset, .. } if offset & 1 != 0 => odd,
            Place::Memory { .. } => even,
        }
    }
}

impl Cpu {
    /// The segment an operand is in: the prefix's, or its usual one.
    #[inline]
    fn segment_or(&self, usual: usize) -> usize {
        self.segment.map_or(usual, usize::from)
    }

    #[inline]
    fn operands<B: Bus>(&mut self, bus: &mut B) -> Operands {
        let m = self.fetch(bus);
        let reg = usize::from(m >> 3 & 7);
        if m >= 0xC0 {
            return Operands {
                reg,
                place: Place::Register(usize::from(m & 7)),
            };
        }
        let r = &self.r;
        let (base, segment) = match m & 7 {
            0 => (r[BW].wrapping_add(r[IX]), DS0),
            1 => (r[BW].wrapping_add(r[IY]), DS0),
            2 => (r[BP].wrapping_add(r[IX]), SS),
            3 => (r[BP].wrapping_add(r[IY]), SS),
            4 => (r[IX], DS0),
            5 => (r[IY], DS0),
            6 if m < 0x40 => (0, DS0),
            6 => (r[BP], SS),
            _ => (r[BW], DS0),
        };
        let displacement = match m >> 6 {
            0 if m & 7 != 6 => 0,
            1 => self.fetch(bus) as i8 as u16,
            _ => self.fetch16(bus),
        };
        let place = Place::Memory {
            segment: self.segment_or(segment),
            offset: base.wrapping_add(displacement),
        };
        Operands { reg, place }
    }

    #[inline]
    fn get<B: Bus>(&mut self, bus: &mut B, place: Place, wide: bool) -> u32 {
        match (place, wide) {
            (Place::Register(n), true) => u32::from(self.r[n]),
            (Place::Register(n), false) => u32::from(self.byte(n)),
            (Place::Memory { segment, offset }, true) => {
                u32::from(self.load16(bus, segment, offset))
            }
            (Place::Memory { segment, offset }, false) => {
                u32::from(self.load8(bus, segment, offset))
            }
        }
    }

    #[inline]
    fn put<B: Bus>(&mut self, bus: &mut B, place: Place, wide: bool, value: u32) {
        match (place, wide) {
            (Place::Register(n), true) => self.r[n] = value as u16,
            (Place::Register(n), false) => self.set_byte(n, value as u8),
            (Place::Memory { segment, offset }, true) => {
                self.store16(bus, segment, offset, value as u16)
            }
            (Place::Memory { segment, offset }, false) => {
                self.store8(bus, segment, offset, value as u8)
            }
        }
    }

    /// The word after the one a far pointer begins with. A register has none; the chip then uses what is left over from
    /// before, which no program relies on.
    fn second_word<B: Bus>(&mut self, bus: &mut B, place: Place) -> u16 {
        match place {
            Place::Register(n) => self.r[n],
            Place::Memory { segment, offset } => self.load16(bus, segment, offset.wrapping_add(2)),
        }
    }

    #[inline]
    fn register(&self, n: usize, wide: bool) -> u32 {
        if wide {
            u32::from(self.r[n])
        } else {
            u32::from(self.byte(n))
        }
    }

    #[inline]
    fn set_register(&mut self, n: usize, wide: bool, value: u32) {
        if wide {
            self.r[n] = value as u16;
        } else {
            self.set_byte(n, value as u8);
        }
    }

    #[inline]
    fn immediate<B: Bus>(&mut self, bus: &mut B, wide: bool) -> u32 {
        if wide {
            u32::from(self.fetch16(bus))
        } else {
            u32::from(self.fetch(bus))
        }
    }

    fn jump(&mut self, ip: u16) {
        self.ip = ip;
        self.flush = true;
    }

    /// The step of the index registers in a string instruction.
    #[inline]
    fn stride(&self, wide: bool) -> u16 {
        let size = if wide { 2u16 } else { 1 };
        if self.down { size.wrapping_neg() } else { size }
    }

    /// Returns the opcode it ran.
    pub(crate) fn instruction<B: Bus>(&mut self, bus: &mut B) -> u8 {
        self.segment = None;
        let mut repeat = None;
        let mut lock = false;
        let start = self.ip;
        let opcode = loop {
            let byte = self.fetch_opcode(bus);
            match byte {
                0x26 | 0x2E | 0x36 | 0x3E => {
                    self.segment = Some(byte >> 3 & 3);
                    self.clocks += 2;
                }
                0x64 => repeat = Some(Repeat::CarryClear),
                0x65 => repeat = Some(Repeat::CarrySet),
                0xF2 => repeat = Some(Repeat::NotZero),
                0xF3 => repeat = Some(Repeat::Zero),
                0xF0 => {
                    lock = true;
                    self.clocks += 2;
                }
                _ => break byte,
            }
            if self.ip == start {
                // nothing but prefixes in the whole segment: the chip never gets out of it, the step has to
                return byte;
            }
        };
        if is_string(opcode) {
            match repeat {
                Some(repeat) => {
                    let next = self.ip;
                    let again =
                        next.wrapping_sub(2 + u16::from(lock) + u16::from(self.segment.is_some()));
                    self.repeated(
                        bus,
                        Suspended {
                            repeat,
                            opcode,
                            segment: self.segment,
                            next,
                            again,
                        },
                    );
                }
                None => self.string(bus, opcode),
            }
        } else {
            self.execute(bus, opcode);
        }
        opcode
    }

    pub(crate) fn resume<B: Bus>(&mut self, bus: &mut B, s: Suspended) -> u8 {
        self.segment = s.segment;
        self.ip = s.next;
        self.repeated(bus, s);
        s.opcode
    }

    fn repeated<B: Bus>(&mut self, bus: &mut B, s: Suspended) {
        self.clocks += 2;
        // only the comparisons look at a flag
        let compares = matches!(s.opcode, 0xA6 | 0xA7 | 0xAE | 0xAF);
        while self.r[CW] != 0 {
            self.string(bus, s.opcode);
            self.r[CW] = self.r[CW].wrapping_sub(1);
            let goes_on = match s.repeat {
                _ if !compares => true,
                Repeat::CarryClear => !self.carry,
                Repeat::CarrySet => self.carry,
                Repeat::NotZero => !self.zero,
                Repeat::Zero => self.zero,
            };
            if !goes_on {
                return;
            }
            if self.r[CW] != 0 && !self.in_budget() {
                self.suspended = Some(s);
                self.ip = s.again;
                return;
            }
        }
    }

    fn string<B: Bus>(&mut self, bus: &mut B, opcode: u8) {
        let wide = opcode & 1 != 0;
        let stride = self.stride(wide);
        let from = Place::Memory {
            segment: self.segment_or(DS0),
            offset: self.r[IX],
        };
        let to = Place::Memory {
            segment: DS1,
            offset: self.r[IY],
        };
        let (mut uses_ix, mut uses_iy) = (false, false);
        // the clocks of a word are the ones for the address the index register steps to
        let by_address = |cpu: &Cpu, index: usize| match (wide, cpu.r[index] & 1) {
            (true, 1) => 8,
            _ => 4,
        };
        self.clocks += match opcode {
            0x6C | 0x6D => {
                let port = self.r[DW];
                let v = if wide {
                    u32::from(bus.in16(port))
                } else {
                    u32::from(bus.in8(port))
                };
                self.put(bus, to, wide, v);
                uses_iy = true;
                if wide { 10 } else { 8 }
            }
            0x6E | 0x6F => {
                let v = self.get(bus, from, wide);
                let port = self.r[DW];
                if wide {
                    bus.out16(port, v as u16);
                } else {
                    bus.out8(port, v as u8);
                }
                uses_ix = true;
                if wide { 10 } else { 8 }
            }
            0xA4 | 0xA5 => {
                let v = self.get(bus, from, wide);
                self.put(bus, to, wide, v);
                (uses_ix, uses_iy) = (true, true);
                if wide { 16 } else { 8 }
            }
            0xA6 | 0xA7 => {
                let a = self.get(bus, from, wide);
                let b = self.get(bus, to, wide);
                self.sub(a, b, false, wide);
                (uses_ix, uses_iy) = (true, true);
                14
            }
            0xAA | 0xAB => {
                self.put(bus, to, wide, self.register(AW, wide));
                uses_iy = true;
                by_address(self, IY)
            }
            0xAC | 0xAD => {
                let v = self.get(bus, from, wide);
                self.set_register(AW, wide, v);
                uses_ix = true;
                by_address(self, IX)
            }
            _ => {
                let a = self.register(AW, wide);
                let b = self.get(bus, to, wide);
                self.sub(a, b, false, wide);
                uses_iy = true;
                by_address(self, IY)
            }
        };
        if uses_ix {
            self.r[IX] = self.r[IX].wrapping_add(stride);
        }
        if uses_iy {
            self.r[IY] = self.r[IY].wrapping_add(stride);
        }
    }

    fn condition(&self, n: u8) -> bool {
        let less = self.sign != self.overflow;
        let holds = match n >> 1 & 7 {
            0 => self.overflow,
            1 => self.carry,
            2 => self.zero,
            3 => self.carry || self.zero,
            4 => self.sign,
            5 => self.parity.count_ones() & 1 == 0,
            6 => less,
            _ => less || self.zero,
        };
        holds != (n & 1 != 0)
    }

    fn execute<B: Bus>(&mut self, bus: &mut B, opcode: u8) {
        let wide = opcode & 1 != 0;
        let low = usize::from(opcode & 7);
        self.clocks += match opcode {
            0x0F => self.extended(bus),
            0x00..=0x3F if low < 6 => {
                let operation = opcode >> 3;
                if low >= 4 {
                    let b = self.immediate(bus, wide);
                    let v = self.alu(operation, self.register(AW, wide), b, wide);
                    self.set_register(AW, wide, v);
                    4
                } else {
                    let o = self.operands(bus);
                    let rm = self.get(bus, o.place, wide);
                    let reg = self.register(o.reg, wide);
                    if low < 2 {
                        let v = self.alu(operation, rm, reg, wide);
                        if operation == 7 {
                            o.clocks(2, if wide { 15 } else { 11 }, 11)
                        } else {
                            self.put(bus, o.place, wide, v);
                            o.clocks(2, if wide { 24 } else { 16 }, 16)
                        }
                    } else {
                        let v = self.alu(operation, reg, rm, wide);
                        self.set_register(o.reg, wide, v);
                        o.clocks(2, if wide { 15 } else { 11 }, 11)
                    }
                }
            }
            0x06 | 0x0E | 0x16 | 0x1E => {
                self.push(bus, self.s[usize::from(opcode >> 3)]);
                8
            }
            0x07 | 0x17 | 0x1F => {
                let v = self.pop(bus);
                self.s[usize::from(opcode >> 3)] = v;
                self.hold = true;
                8
            }
            0x27 | 0x2F => {
                let v = self.decimal_adjust(self.byte(0), opcode == 0x2F);
                self.set_byte(0, v);
                3
            }
            0x37 | 0x3F => {
                self.unpacked_adjust(opcode == 0x3F);
                7
            }
            0x40..=0x47 => {
                self.r[low] = self.increment(u32::from(self.r[low]), true) as u16;
                2
            }
            0x48..=0x4F => {
                self.r[low] = self.decrement(u32::from(self.r[low]), true) as u16;
                2
            }
            0x50..=0x57 => {
                // PUSH SP stores what SP is afterwards
                let v = if low == SP {
                    self.r[SP].wrapping_sub(2)
                } else {
                    self.r[low]
                };
                self.push(bus, v);
                8
            }
            0x58..=0x5F => {
                let v = self.pop(bus);
                self.r[low] = v;
                8
            }
            0x60 => {
                let registers = self.r;
                for v in registers {
                    self.push(bus, v);
                }
                35
            }
            0x61 => {
                for n in (0..8).rev() {
                    let v = self.pop(bus);
                    if n != SP {
                        self.r[n] = v;
                    }
                }
                43
            }
            0x62 => {
                let o = self.operands(bus);
                let first = self.get(bus, o.place, true) as i16;
                let last = self.second_word(bus, o.place) as i16;
                let index = self.r[o.reg] as i16;
                if index < first || index > last {
                    self.enter(bus, 5);
                }
                20
            }
            0x63 | 0xF1 if self.v35.is_some() => {
                let vector = self.fetch(bus);
                self.enter(bus, vector);
                // BRKN goes on in the native mode, BRKS in the one that decodes
                self.mode = opcode == 0x63 || self.v35.as_ref().is_none_or(|v| v.decode.is_none());
                50
            }
            0x66 | 0x67 | 0xD8..=0xDF => {
                // for the coprocessor: the chip only makes the read
                let o = self.operands(bus);
                self.get(bus, o.place, true);
                2
            }
            0x68 => {
                let v = self.fetch16(bus);
                self.push(bus, v);
                if self.r[SP] & 1 != 0 { 12 } else { 8 }
            }
            0x6A => {
                let v = self.fetch(bus) as i8 as u16;
                self.push(bus, v);
                if self.r[SP] & 1 != 0 { 11 } else { 7 }
            }
            0x69 | 0x6B => {
                let o = self.operands(bus);
                let a = self.get(bus, o.place, true) as i16;
                let b = if opcode == 0x69 {
                    self.fetch16(bus) as i16
                } else {
                    i16::from(self.fetch(bus) as i8)
                };
                let v = i32::from(a) * i32::from(b);
                self.signed_product_flags(v, true);
                self.r[o.reg] = v as u16;
                if opcode == 0x69 {
                    o.clocks(42, 48, 48)
                } else {
                    o.clocks(34, 40, 40)
                }
            }
            0x70..=0x7F => {
                let d = self.fetch(bus) as i8 as u16;
                // the queue starts again whether it branches or not
                self.flush = true;
                if self.condition(opcode & 15) {
                    self.ip = self.ip.wrapping_add(d);
                    10
                } else {
                    4
                }
            }
            0x80..=0x83 => {
                let o = self.operands(bus);
                let a = self.get(bus, o.place, wide);
                let b = if opcode == 0x83 {
                    u32::from(self.fetch(bus) as i8 as u16)
                } else {
                    self.immediate(bus, wide)
                };
                let v = self.alu(o.reg as u8, a, b, wide);
                if o.reg == 7 {
                    o.clocks(4, if wide { 17 } else { 13 }, 13)
                } else {
                    self.put(bus, o.place, wide, v);
                    o.clocks(4, if wide { 26 } else { 18 }, 18)
                }
            }
            0x84 | 0x85 => {
                let o = self.operands(bus);
                let v = self.get(bus, o.place, wide) & self.register(o.reg, wide);
                self.logic(v, wide);
                o.clocks(2, if wide { 14 } else { 10 }, 10)
            }
            0x86 | 0x87 => {
                let o = self.operands(bus);
                let (a, b) = (self.get(bus, o.place, wide), self.register(o.reg, wide));
                self.set_register(o.reg, wide, a);
                self.put(bus, o.place, wide, b);
                if wide {
                    o.clocks(3, 24, 16)
                } else {
                    o.clocks(3, 18, 18)
                }
            }
            0x88 | 0x89 => {
                let o = self.operands(bus);
                self.put(bus, o.place, wide, self.register(o.reg, wide));
                o.clocks(2, if wide { 13 } else { 9 }, 9)
            }
            0x8A | 0x8B => {
                let o = self.operands(bus);
                let v = self.get(bus, o.place, wide);
                self.set_register(o.reg, wide, v);
                o.clocks(2, if wide { 15 } else { 11 }, 11)
            }
            0x8C => {
                let o = self.operands(bus);
                self.put(bus, o.place, true, u32::from(self.s[o.reg & 3]));
                self.hold = true;
                o.clocks(2, 14, 10)
            }
            0x8E => {
                let o = self.operands(bus);
                self.s[o.reg & 3] = self.get(bus, o.place, true) as u16;
                self.hold = true;
                o.clocks(2, 15, 11)
            }
            0x8D => {
                let o = self.operands(bus);
                if let Place::Memory { offset, .. } = o.place {
                    self.r[o.reg] = offset;
                }
                4
            }
            0x8F => {
                // the address of the operand is worked out before SP moves
                let o = self.operands(bus);
                let v = self.pop(bus);
                self.put(bus, o.place, true, u32::from(v));
                21
            }
            0x90..=0x97 => {
                self.r.swap(AW, low);
                3
            }
            0x98 => {
                self.r[AW] = self.byte(0) as i8 as u16;
                2
            }
            0x99 => {
                self.r[DW] = if self.r[AW] & 0x8000 != 0 { 0xFFFF } else { 0 };
                4
            }
            0x9A => {
                let (ip, ps) = (self.fetch16(bus), self.fetch16(bus));
                self.push(bus, self.s[PS]);
                self.push(bus, self.ip);
                self.s[PS] = ps;
                self.jump(ip);
                if self.r[SP] & 1 != 0 { 29 } else { 21 }
            }
            0x9B => {
                if self.poll {
                    self.ip = self.last_ip;
                }
                5
            }
            0x9C => {
                let v = self.psw();
                self.push(bus, v);
                8
            }
            0x9D => {
                let v = self.pop(bus);
                let enabled = self.interrupt;
                self.set_psw(v);
                self.hold_int = self.interrupt && !enabled;
                8
            }
            0x9E => {
                let v = self.byte(4);
                self.set_low_psw(v);
                3
            }
            0x9F => {
                let v = self.psw() as u8;
                self.set_byte(4, v);
                3
            }
            0xA0..=0xA3 => {
                let offset = self.fetch16(bus);
                let place = Place::Memory {
                    segment: self.segment_or(DS0),
                    offset,
                };
                let odd = wide && offset & 1 != 0;
                if opcode < 0xA2 {
                    let v = self.get(bus, place, wide);
                    self.set_register(AW, wide, v);
                    if odd { 14 } else { 10 }
                } else {
                    self.put(bus, place, wide, self.register(AW, wide));
                    if odd { 13 } else { 9 }
                }
            }
            0xA8 | 0xA9 => {
                let v = self.immediate(bus, wide) & self.register(AW, wide);
                self.logic(v, wide);
                4
            }
            0xB0..=0xB7 => {
                let v = self.fetch(bus);
                self.set_byte(low, v);
                4
            }
            0xB8..=0xBF => {
                self.r[low] = self.fetch16(bus);
                4
            }
            0xC0 | 0xC1 | 0xD0..=0xD3 => {
                let o = self.operands(bus);
                let v = self.get(bus, o.place, wide);
                let count = match opcode {
                    0xC0 | 0xC1 => self.fetch(bus),
                    0xD0 | 0xD1 => 1,
                    _ => self.byte(CW),
                };
                if count != 0 {
                    let v = self.shift(o.reg as u8, v, count, wide);
                    self.put(bus, o.place, wide, v);
                }
                if matches!(opcode, 0xD0 | 0xD1) {
                    // a shift by one costs a clock more than a rotation by one
                    o.clocks(6, 16, 16) + i32::from(o.reg >= 4)
                } else {
                    o.clocks(7, 19, 19) + i32::from(count)
                }
            }
            0xC2 | 0xC3 => {
                let more = if opcode == 0xC2 { self.fetch16(bus) } else { 0 };
                let ip = self.pop(bus);
                self.r[SP] = self.r[SP].wrapping_add(more);
                self.jump(ip);
                if opcode == 0xC2 { 24 } else { 19 }
            }
            0xC4 | 0xC5 => {
                let o = self.operands(bus);
                let first = self.get(bus, o.place, true) as u16;
                let second = self.second_word(bus, o.place);
                self.r[o.reg] = first;
                self.s[if opcode == 0xC4 { DS1 } else { DS0 }] = second;
                o.clocks(18, 26, 18)
            }
            0xC6 | 0xC7 => {
                let o = self.operands(bus);
                let v = self.immediate(bus, wide);
                self.put(bus, o.place, wide, v);
                let memory = if wide { 15 } else { 11 };
                o.clocks(4, memory, memory)
            }
            0xC8 => self.prepare(bus),
            0xC9 => {
                self.r[SP] = self.r[BP];
                self.r[BP] = self.pop(bus);
                8
            }
            0xCA | 0xCB => {
                let more = if opcode == 0xCA { self.fetch16(bus) } else { 0 };
                let ip = self.pop(bus);
                self.s[PS] = self.pop(bus);
                self.r[SP] = self.r[SP].wrapping_add(more);
                self.jump(ip);
                if opcode == 0xCA { 32 } else { 29 }
            }
            0xCC => {
                self.enter(bus, 3);
                50
            }
            0xCD => {
                let vector = self.fetch(bus);
                self.enter(bus, vector);
                50
            }
            0xCE => {
                if self.overflow {
                    self.enter(bus, 4);
                    52
                } else {
                    3
                }
            }
            0xCF => {
                let ip = self.pop(bus);
                self.s[PS] = self.pop(bus);
                let psw = self.pop(bus);
                self.set_psw(psw);
                self.jump(ip);
                8 + 39
            }
            0xD4 => {
                let base = self.fetch(bus);
                let al = self.byte(0);
                let (high, low) = match al.checked_div(base) {
                    Some(q) => (q, al % base),
                    None => (0xFF, al),
                };
                self.r[AW] = u16::from_le_bytes([low, high]);
                self.logic(u32::from(low), false);
                15
            }
            0xD5 => {
                // the base is always ten here, whatever the instruction says
                self.fetch(bus);
                let tens = u32::from(self.byte(4).wrapping_mul(10));
                self.r[AW] = self.add(u32::from(self.byte(0)), tens, false, false) as u16;
                7
            }
            // D6 is a second TRANS
            0xD6 | 0xD7 => {
                let offset = self.r[BW].wrapping_add(self.r[AW] & 0xFF);
                let v = self.load8(bus, self.segment_or(DS0), offset);
                self.set_byte(0, v);
                9
            }
            0xE0..=0xE3 => {
                let d = self.fetch(bus) as i8 as u16;
                if opcode != 0xE3 {
                    self.r[CW] = self.r[CW].wrapping_sub(1);
                }
                let goes = match opcode {
                    0xE0 => self.r[CW] != 0 && !self.zero,
                    0xE1 => self.r[CW] != 0 && self.zero,
                    0xE2 => self.r[CW] != 0,
                    _ => self.r[CW] == 0,
                };
                if goes {
                    self.ip = self.ip.wrapping_add(d);
                    if opcode < 0xE2 { 14 } else { 13 }
                } else {
                    5
                }
            }
            0xE4..=0xE7 | 0xEC..=0xEF => {
                let direct = opcode < 0xE8;
                let port = if direct {
                    u16::from(self.fetch(bus))
                } else {
                    self.r[DW]
                };
                let input = opcode & 2 == 0;
                match (input, wide) {
                    (true, true) => self.r[AW] = bus.in16(port),
                    (true, false) => {
                        let v = bus.in8(port);
                        self.set_byte(0, v);
                    }
                    (false, true) => bus.out16(port, self.r[AW]),
                    (false, false) => bus.out8(port, self.r[AW] as u8),
                }
                let base = if input && direct { 9 } else { 8 };
                base + if wide && port & 1 != 0 { 4 } else { 0 }
            }
            0xE8 => {
                let d = self.fetch16(bus);
                self.push(bus, self.ip);
                self.jump(self.ip.wrapping_add(d));
                24
            }
            0xE9 => {
                let d = self.fetch16(bus);
                self.jump(self.ip.wrapping_add(d));
                15
            }
            0xEA => {
                let (ip, ps) = (self.fetch16(bus), self.fetch16(bus));
                self.s[PS] = ps;
                self.jump(ip);
                27
            }
            0xEB => {
                let d = self.fetch(bus) as i8 as u16;
                self.ip = self.ip.wrapping_add(d);
                12
            }
            0xF4 => {
                self.halted = true;
                2
            }
            0xF5 => {
                self.carry = !self.carry;
                2
            }
            0xF6 | 0xF7 => self.group_f6(bus, wide),
            0xF8 | 0xF9 => {
                self.carry = wide;
                2
            }
            0xFA | 0xFB => {
                // an interrupt that waited comes after the instruction behind EI
                self.hold_int = wide && !self.interrupt;
                self.interrupt = wide;
                2
            }
            0xFC | 0xFD => {
                self.down = wide;
                2
            }
            0xFE | 0xFF => self.group_fe(bus, wide),
            _ => 10,
        };
    }

    fn product_flags(&mut self, overflow: bool) {
        self.carry = overflow;
        self.overflow = overflow;
    }

    /// Carry and overflow say that a signed product needs its upper half. The others are those of the lower half added to
    /// itself, which is how the chip gets at its sign.
    fn signed_product_flags(&mut self, product: i32, wide: bool) {
        let low = product as u32 & mask(wide);
        self.add(low, low, false, wide);
        self.product_flags(product != signed(low, wide));
    }

    fn prepare<B: Bus>(&mut self, bus: &mut B) -> i32 {
        let size = self.fetch16(bus);
        let level = self.fetch(bus);
        self.push(bus, self.r[BP]);
        let frame = self.r[SP];
        let mut clocks = 23;
        if level > 0 {
            for i in 1..u16::from(level) {
                let v = self.load16(bus, SS, self.r[BP].wrapping_sub(2 * i));
                self.push(bus, v);
                clocks += 16;
            }
            self.push(bus, frame);
        }
        self.r[BP] = frame;
        self.r[SP] = self.r[SP].wrapping_sub(size);
        clocks
    }

    fn group_f6<B: Bus>(&mut self, bus: &mut B, wide: bool) -> i32 {
        let o = self.operands(bus);
        let v = self.get(bus, o.place, wide);
        match o.reg {
            0 | 1 => {
                let v = v & self.immediate(bus, wide);
                self.logic(v, wide);
                o.clocks(4, 11, 11)
            }
            2 => {
                self.put(bus, o.place, wide, !v);
                o.clocks(2, 16, 16)
            }
            3 => {
                let v = self.sub(0, v, false, wide);
                self.put(bus, o.place, wide, v);
                o.clocks(2, 16, 16)
            }
            4 => {
                let product = self.register(AW, wide) * v;
                self.set_product(product, wide);
                self.product_flags(product > mask(wide));
                o.clocks(30, 36, 36)
            }
            5 => {
                let a = signed(self.register(AW, wide), wide);
                let product = a * signed(v, wide);
                self.set_product(product as u32, wide);
                self.signed_product_flags(product, wide);
                o.clocks(47, 53, 53)
            }
            6 => {
                self.divide(bus, v, wide);
                o.clocks(25, 31, 31)
            }
            _ => {
                self.divide_signed(bus, v, wide);
                o.clocks(43, 49, 49)
            }
        }
    }

    /// The upper half of the dividend is compared with the divisor first; the flags are that comparison's, and without a
    /// borrow the quotient would be too large.
    fn divide<B: Bus>(&mut self, bus: &mut B, by: u32, wide: bool) {
        let dividend = self.dividend(wide);
        self.sub(dividend >> if wide { 16 } else { 8 }, by, false, wide);
        if self.carry {
            self.set_quotient(dividend / by, dividend % by, wide);
        } else {
            self.enter(bus, 0);
        }
    }

    /// The same with the amounts, whose quotient must also leave room for a sign: the lowest negative number is an overflow.
    fn divide_signed<B: Bus>(&mut self, bus: &mut B, by: u32, wide: bool) {
        let dividend = if wide {
            i64::from(self.dividend(true) as i32)
        } else {
            i64::from(self.dividend(false) as u16 as i16)
        };
        let divisor = signed(by, wide);
        let (amount, by) = (dividend.unsigned_abs() as u32, divisor.unsigned_abs());
        self.sub(amount >> if wide { 16 } else { 8 }, by, false, wide);
        if !self.carry {
            return self.enter(bus, 0);
        }
        let (quotient, remainder) = (amount / by, amount % by);
        self.logic(quotient, wide);
        if self.sign {
            return self.enter(bus, 0);
        }
        let with_sign = |v: u32, negative: bool| if negative { v.wrapping_neg() } else { v };
        self.set_quotient(
            with_sign(quotient, (dividend < 0) != (divisor < 0)),
            with_sign(remainder, dividend < 0),
            wide,
        );
    }

    fn dividend(&self, wide: bool) -> u32 {
        if wide {
            u32::from(self.r[DW]) << 16 | u32::from(self.r[AW])
        } else {
            u32::from(self.r[AW])
        }
    }

    fn set_product(&mut self, v: u32, wide: bool) {
        self.r[AW] = v as u16;
        if wide {
            self.r[DW] = (v >> 16) as u16;
        }
    }

    fn set_quotient(&mut self, quotient: u32, remainder: u32, wide: bool) {
        if wide {
            self.r[AW] = quotient as u16;
            self.r[DW] = remainder as u16;
        } else {
            self.set_byte(0, quotient as u8);
            self.set_byte(4, remainder as u8);
        }
    }

    fn group_fe<B: Bus>(&mut self, bus: &mut B, wide: bool) -> i32 {
        let o = self.operands(bus);
        let v = self.get(bus, o.place, wide);
        match o.reg {
            0 | 1 => {
                let v = if o.reg == 0 {
                    self.increment(v, wide)
                } else {
                    self.decrement(v, wide)
                };
                self.put(bus, o.place, wide, v);
                o.clocks(2, if wide { 24 } else { 16 }, 16)
            }
            2 if wide => {
                self.push(bus, self.ip);
                self.jump(v as u16);
                o.clocks(16, 20, 20)
            }
            3 if wide => {
                let ps = self.second_word(bus, o.place);
                self.push(bus, self.s[PS]);
                self.push(bus, self.ip);
                self.s[PS] = ps;
                self.jump(v as u16);
                o.clocks(16, 26, 26)
            }
            4 if wide => {
                self.jump(v as u16);
                13
            }
            5 if wide => {
                self.s[PS] = self.second_word(bus, o.place);
                self.jump(v as u16);
                15
            }
            6 | 7 if wide => {
                let sp = matches!(o.place, Place::Register(SP));
                self.push(
                    bus,
                    if sp {
                        (v as u16).wrapping_sub(2)
                    } else {
                        v as u16
                    },
                );
                4
            }
            _ => 2,
        }
    }

    /// The instructions behind `0F`.
    fn extended<B: Bus>(&mut self, bus: &mut B) -> i32 {
        let opcode = self.fetch(bus);
        let wide = opcode & 1 != 0;
        match opcode {
            0x10..=0x1F => {
                let o = self.operands(bus);
                let v = self.get(bus, o.place, wide);
                let direct = opcode >= 0x18;
                let bit = if direct {
                    self.fetch(bus)
                } else {
                    self.byte(CW)
                };
                let bit = 1 << (bit & if wide { 15 } else { 7 });
                let clocks = match opcode >> 1 & 3 {
                    0 => {
                        self.logic(v & bit, wide);
                        3
                    }
                    1 => {
                        self.put(bus, o.place, wide, v & !bit);
                        5
                    }
                    2 => {
                        self.put(bus, o.place, wide, v | bit);
                        4
                    }
                    _ => {
                        self.put(bus, o.place, wide, v ^ bit);
                        4
                    }
                };
                clocks + i32::from(direct)
            }
            0x20 | 0x22 | 0x26 => self.decimal_string(bus, opcode),
            0x28 | 0x2A => {
                let o = self.operands(bus);
                let v = self.get(bus, o.place, false) as u8;
                let al = self.byte(0);
                // the upper digit of AL is not kept: the chip turns AL and the operand as one
                let (memory, al) = if opcode == 0x28 {
                    (v << 4 | al & 15, al << 4 | v >> 4)
                } else {
                    (al << 4 | v >> 4, v)
                };
                self.put(bus, o.place, false, u32::from(memory));
                self.set_byte(0, al);
                if opcode == 0x28 {
                    o.clocks(13, 28, 28)
                } else {
                    o.clocks(17, 32, 32)
                }
            }
            0x31 | 0x33 | 0x39 | 0x3B => self.bit_field(bus, opcode),
            0x25 | 0x2D | 0x91 | 0x92 | 0x94 | 0x95 | 0x9C if self.v35.is_some() => {
                self.bank_control(bus, opcode)
            }
            0xFF => {
                self.fetch(bus);
                50
            }
            _ => 2,
        }
    }

    /// `ADD4S`, `SUB4S` and `CMP4S`: decimal strings of CL digits at DS0:IX and DS1:IY.
    fn decimal_string<B: Bus>(&mut self, bus: &mut B, opcode: u8) -> i32 {
        let bytes = u16::from(self.byte(CW)).div_ceil(2);
        let source = self.segment_or(DS0);
        let mut zero = true;
        self.carry = false;
        for i in 0..bytes {
            let to = self.r[IY].wrapping_add(i);
            let b = u32::from(self.load8(bus, source, self.r[IX].wrapping_add(i)));
            let a = u32::from(self.load8(bus, DS1, to));
            let v = if opcode == 0x20 {
                self.add(a, b, self.carry, false)
            } else {
                self.sub(a, b, self.carry, false)
            };
            let v = self.decimal_adjust(v as u8, opcode != 0x20);
            zero &= v == 0;
            if opcode != 0x26 {
                self.store8(bus, DS1, to, v);
            }
        }
        // a sum that is all zeros but for its carry is not zero
        zero &= !self.carry;
        self.overflow = false;
        self.sign = self.carry;
        self.aux = self.carry;
        self.zero = zero;
        self.parity = u8::from(!zero);
        7 + 19 * i32::from(bytes)
    }

    /// `INS` and `EXT`: a field of 1 to 16 bits at a bit offset, into and out of memory.
    fn bit_field<B: Bus>(&mut self, bus: &mut B, opcode: u8) -> i32 {
        let m = self.fetch(bus);
        let position = usize::from(m & 7);
        let length = if opcode & 8 != 0 {
            self.fetch(bus)
        } else {
            self.byte(usize::from(m >> 3 & 7))
        };
        let insert = opcode & 2 == 0;
        let length = u32::from(length & 15) + 1;
        if !insert {
            // AW serves as a scratch register before the position is read, which matters when that is AL or AH
            self.r[AW] = 16 - length as u16;
        }
        let offset = u32::from(self.byte(position) & 15);
        let end = offset + length;
        let field = (1u32 << length) - 1;
        let (segment, index) = if insert {
            (DS1, IY)
        } else {
            (self.segment_or(DS0), IX)
        };
        let at = self.r[index];
        let second = at.wrapping_add(2);
        let mut value = u32::from(self.load16(bus, segment, at));
        // the new position is written before AW is used again
        self.set_byte(position, (end & 15) as u8);
        if insert {
            let bits = u32::from(self.r[AW]) & field;
            value = value & !(field << offset) | bits << offset;
            self.store16(bus, segment, at, value as u16);
            if end > 16 {
                let high = u32::from(self.load16(bus, segment, second));
                let high = high & !(field >> (16 - offset)) | bits >> (16 - offset);
                self.store16(bus, segment, second, high as u16);
            }
            self.sub(15, end, false, true);
        } else {
            if end > 16 {
                value |= u32::from(self.load16(bus, segment, second)) << 16;
            }
            // the scratch value is how far the field, moved to the top of a word, goes down again
            let down = u32::from(self.r[AW]);
            let top = if end <= 16 {
                value << (16 - end)
            } else {
                value >> (end - 16)
            } & 0xFFFF;
            self.r[AW] = top.checked_shr(down).unwrap_or(0) as u16;
            self.sub(15, end - 1, false, true);
        }
        if end > 15 {
            self.r[index] = second;
        }
        let odd = self.r[index] & 1 != 0;
        match opcode {
            0x31 if odd => 113,
            0x31 => 117,
            0x33 if odd => 59,
            0x33 => 55,
            0x39 if odd => 103,
            0x39 => 87,
            _ if odd => 52,
            _ => 44,
        }
    }

    /// The V35's instructions for register banks and interrupts.
    fn bank_control<B: Bus>(&mut self, bus: &mut B, opcode: u8) -> i32 {
        use crate::v35::{PC_SAVE, PSW_SAVE};
        let word = |cpu: &Cpu, n: usize| cpu.v35.as_ref().map_or(0, |v| v.bank_word(n));
        match opcode {
            // MOVSPA: the stack of the bank that was interrupted
            0x25 => {
                let from = (word(self, PSW_SAVE) >> 12 & 7) as u8;
                if let Some(v) = &mut self.v35 {
                    let (mut r, mut s) = (self.r, self.s);
                    v.store_registers(&self.r, &self.s);
                    let current = std::mem::replace(&mut v.bank, from);
                    v.load_registers(&mut r, &mut s);
                    v.bank = current;
                    self.r[SP] = r[SP];
                    self.s[SS] = s[SS];
                }
                16
            }
            0x2D => {
                let bank = self.bank_operand(bus);
                self.switch_bank(bank);
                15
            }
            // RETRBI
            0x91 => {
                let (psw, ip) = (word(self, PSW_SAVE), word(self, PC_SAVE));
                self.set_psw(psw);
                self.select_bank((psw >> 12 & 7) as u8);
                self.jump(ip);
                12
            }
            // FINT
            0x92 => {
                if let Some(v) = &mut self.v35 {
                    v.finish();
                }
                self.hold = true;
                2
            }
            // TSKSW
            0x94 => {
                let bank = self.bank_operand(bus);
                let (psw, ip) = (self.psw(), self.ip);
                if let Some(v) = &mut self.v35 {
                    v.set_bank_word(PSW_SAVE, psw);
                    v.set_bank_word(PC_SAVE, ip);
                }
                self.select_bank(bank);
                let (psw, ip) = (word(self, PSW_SAVE), word(self, PC_SAVE));
                self.set_psw(psw);
                self.jump(ip);
                20
            }
            // MOVSPB: this stack for another bank
            0x95 => {
                let bank = self.bank_operand(bus);
                let (sp, ss) = (self.r[SP], self.s[SS]);
                if let Some(v) = &mut self.v35 {
                    let current = std::mem::replace(&mut v.bank, bank);
                    v.set_bank_word(5, ss);
                    v.set_bank_word(11, sp);
                    v.bank = current;
                }
                11
            }
            // BTCLR
            _ => {
                let (register, bit) = (self.fetch(bus), self.fetch(bus));
                let d = self.fetch(bus) as i8 as u16;
                if self
                    .v35
                    .as_mut()
                    .is_some_and(|v| v.test_and_clear(register, bit))
                {
                    self.jump(self.ip.wrapping_add(d));
                    29
                } else {
                    21
                }
            }
        }
    }

    fn bank_operand<B: Bus>(&mut self, bus: &mut B) -> u8 {
        let m = self.fetch(bus);
        (self.r[usize::from(m & 7)] & 7) as u8
    }
}

fn is_string(opcode: u8) -> bool {
    matches!(opcode, 0x6C..=0x6F | 0xA4..=0xA7 | 0xAA..=0xAF)
}

fn signed(v: u32, wide: bool) -> i32 {
    if wide {
        i32::from(v as u16 as i16)
    } else {
        i32::from(v as u8 as i8)
    }
}
