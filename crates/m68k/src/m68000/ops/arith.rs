//! Integer arithmetic: ADD, SUB in all their forms (register, memory, address, extended, immediate, quick), CMP,
//! CMPA, CMPM, CMPI, NEG, NEGX (PRM chapter 4; flags from PRM 3.4 / Table 3-18).
//!
//! Timing: the bus cycles fall out of the operand accesses; the internal clocks added here are the differences UM
//! Tables 8-4 to 8-7 give for long operations on registers and for address-register destinations.

use crate::bus::{Bus, Size};
use crate::m68000::Timing;
use crate::m68000::cpu::{Cpu, Fault};
use crate::m68000::ea::{Loc, field, sext16};
use crate::m68000::opcodes::{Alu, Sz};
use crate::m68000::ops::move_::src_field;

const X: u16 = 0x10;
const N: u16 = 0x08;
const Z: u16 = 0x04;
const V: u16 = 0x02;
const C: u16 = 0x01;

/// The source of a two-operand instruction is a register or an immediate (UM: "8 if the effective address is
/// register direct or immediate" for the long forms).
fn reg_or_imm(mode: u16, reg: u16) -> bool {
    mode <= 1 || (mode == 7 && reg == 4)
}

impl<T: Timing> Cpu<T> {
    fn set_ccr(&mut self, ccr: u16) {
        self.set_sr((self.sr() & 0xFF00) | ccr);
    }

    fn x_flag(&self) -> u32 {
        ((self.sr() >> 4) & 1) as u32
    }

    /// `d + s (+ x)` at `sz`, setting the flags. `extend`: ADDX, where Z is only ever cleared.
    pub(crate) fn alu_add(&mut self, d: u32, s: u32, x: u32, sz: Sz, extend: bool) -> u32 {
        let r = d.wrapping_add(s).wrapping_add(x) & sz.mask();
        let (d, s, msb) = (d & sz.mask(), s & sz.mask(), sz.msb());
        let carry = ((s & d) | (!r & (s | d))) & msb != 0;
        let overflow = (s ^ r) & (d ^ r) & msb != 0;
        self.set_arith_flags(r, sz, carry, overflow, extend, true);
        r
    }

    /// `d - s (- x)` at `sz`, setting the flags. `extend`: SUBX/NEGX; `set_x`: false for CMP.
    pub(crate) fn alu_sub(
        &mut self,
        d: u32,
        s: u32,
        x: u32,
        sz: Sz,
        extend: bool,
        set_x: bool,
    ) -> u32 {
        let r = d.wrapping_sub(s).wrapping_sub(x) & sz.mask();
        let (d, s, msb) = (d & sz.mask(), s & sz.mask(), sz.msb());
        let borrow = ((s & !d) | (r & !d) | (s & r)) & msb != 0;
        let overflow = (s ^ d) & (r ^ d) & msb != 0;
        self.set_arith_flags(r, sz, borrow, overflow, extend, set_x);
        r
    }

    fn set_arith_flags(
        &mut self,
        r: u32,
        sz: Sz,
        carry: bool,
        overflow: bool,
        extend: bool,
        set_x: bool,
    ) {
        let old = self.sr() & 0x1F;
        let mut ccr = if set_x { 0 } else { old & X };
        if carry {
            ccr |= C | if set_x { X } else { 0 };
        }
        if overflow {
            ccr |= V;
        }
        if r & sz.msb() != 0 {
            ccr |= N;
        }
        if r == 0 && (!extend || old & Z != 0) {
            ccr |= Z;
        }
        self.set_ccr(ccr);
    }

    fn alu(&mut self, alu: Alu, d: u32, s: u32, sz: Sz) -> u32 {
        match alu {
            Alu::Add => self.alu_add(d, s, 0, sz, false),
            Alu::Sub => self.alu_sub(d, s, 0, sz, false, true),
        }
    }

    /// ADD/SUB `<ea>,Dn`.
    pub(crate) fn op_arith<B: Bus, const S: u8, const E: u8>(
        &mut self,
        bus: &mut B,
        op: u16,
        alu: Alu,
    ) -> Result<(), Fault> {
        let sz = Sz::of::<S>();
        let (m, r) = field::<E>(op);
        let src = self.ea(bus, m, r, sz, false)?;
        let s = self.read_loc(bus, src, sz)?;
        let dn = ((op >> 9) & 7) as usize;
        let v = self.alu(alu, self.d[dn], s, sz);
        self.d[dn] = (self.d[dn] & !sz.mask()) | v;
        let extra = match sz {
            Sz::L if reg_or_imm(m, r) => 4,
            Sz::L => 2,
            _ => 0,
        };
        self.prefetch_then_idle(bus, extra)
    }

    /// ADD/SUB `Dn,<ea>` (memory destination).
    pub(crate) fn op_arith_mem<B: Bus, const S: u8, const E: u8>(
        &mut self,
        bus: &mut B,
        op: u16,
        alu: Alu,
    ) -> Result<(), Fault> {
        let sz = Sz::of::<S>();
        let (m, r) = field::<E>(op);
        let dst = self.ea(bus, m, r, sz, false)?;
        let d = self.read_loc(bus, dst, sz)?;
        let s = self.d[((op >> 9) & 7) as usize];
        let v = self.alu(alu, d, s, sz);
        self.prefetch_next(bus)?;
        self.write_loc_rmw(bus, dst, sz, v)
    }

    /// ADDA/SUBA: the source (a word sign-extended) on all 32 bits of An; no flags.
    pub(crate) fn op_arith_a<B: Bus, const S: u8, const E: u8>(
        &mut self,
        bus: &mut B,
        op: u16,
        alu: Alu,
    ) -> Result<(), Fault> {
        let sz = Sz::of::<S>();
        let (m, r) = field::<E>(op);
        let src = self.ea(bus, m, r, sz, false)?;
        let s = self.read_loc(bus, src, sz)?;
        let s = if sz == Sz::W { sext16(s) } else { s };
        let an = ((op >> 9) & 7) as usize;
        let v = match alu {
            Alu::Add => self.an(an).wrapping_add(s),
            Alu::Sub => self.an(an).wrapping_sub(s),
        };
        self.set_an(an, v);
        let extra = if sz == Sz::W || reg_or_imm(m, r) {
            4
        } else {
            2
        };
        self.prefetch_then_idle(bus, extra)
    }

    /// ADDX/SUBX `Dy,Dx` or `-(Ay),-(Ax)`.
    pub(crate) fn op_arith_x<B: Bus>(
        &mut self,
        bus: &mut B,
        op: u16,
        alu: Alu,
        sz: Sz,
    ) -> Result<(), Fault> {
        let rx = ((op >> 9) & 7) as usize;
        let ry = (op & 7) as usize;
        let x = self.x_flag();
        if op & 8 == 0 {
            let (d, s) = (self.d[rx], self.d[ry]);
            let v = match alu {
                Alu::Add => self.alu_add(d, s, x, sz, true),
                Alu::Sub => self.alu_sub(d, s, x, sz, true, true),
            };
            self.d[rx] = (self.d[rx] & !sz.mask()) | v;
            self.prefetch_then_idle(bus, if sz == Sz::L { 4 } else { 0 })
        } else {
            // UM Table 8-11: 18 (byte, word) / 30 (long) clocks; the two predecrements share 2 internal clocks.
            self.idle(2);
            self.check_predec_long(ry, sz)?;
            let src = self.ea(bus, 4, ry as u16, sz, true)?;
            let s = self.read_loc_low_first(bus, src, sz)?;
            self.check_predec_long(rx, sz)?;
            let dst = self.ea(bus, 4, rx as u16, sz, true)?;
            let d = self.read_loc_low_first(bus, dst, sz)?;
            let v = match alu {
                Alu::Add => self.alu_add(d, s, x, sz, true),
                Alu::Sub => self.alu_sub(d, s, x, sz, true, true),
            };
            if let (Loc::Mem(a), Sz::L) = (dst, sz) {
                // A long goes out low word first, and the queue is refilled between the two writes.
                let fc = self.data_fc();
                self.bus_write(bus, a.wrapping_add(2), Size::Word, v & 0xFFFF, fc)?;
                self.prefetch_next(bus)?;
                return self.bus_write(bus, a, Size::Word, v >> 16, fc);
            }
            self.prefetch_next(bus)?;
            self.write_loc(bus, dst, sz, v)
        }
    }

    /// ADDX/SUBX `-(An)` on a long read the low word first: at an odd address the fault comes after An has moved
    /// by 2 only, at that word (SingleStepTests).
    fn check_predec_long(&mut self, r: usize, sz: Sz) -> Result<(), Fault> {
        let low = self.an(r).wrapping_sub(2);
        if sz == Sz::L && low & 1 != 0 {
            self.set_an(r, low);
            let fc = self.data_fc();
            return Err(Fault::Address {
                addr: low,
                write: false,
                fc,
                instruction: false,
            });
        }
        Ok(())
    }

    /// The immediate operand of an `xxxI` instruction, which precedes the effective address's extension words.
    pub(crate) fn immediate<B: Bus>(&mut self, bus: &mut B, sz: Sz) -> Result<u32, Fault> {
        Ok(match sz {
            Sz::B => self.extension(bus)? as u32 & 0xFF,
            Sz::W => self.extension(bus)? as u32,
            Sz::L => {
                let hi = self.extension(bus)? as u32;
                hi << 16 | self.extension(bus)? as u32
            }
        })
    }

    /// ADDI/SUBI `#imm,<ea>`.
    pub(crate) fn op_arith_i<B: Bus, const S: u8, const E: u8>(
        &mut self,
        bus: &mut B,
        op: u16,
        alu: Alu,
    ) -> Result<(), Fault> {
        let sz = Sz::of::<S>();
        let s = self.immediate(bus, sz)?;
        let (m, r) = field::<E>(op);
        let dst = self.ea(bus, m, r, sz, false)?;
        let d = self.read_loc(bus, dst, sz)?;
        let v = self.alu(alu, d, s, sz);
        if matches!(dst, Loc::D(_)) && sz == Sz::L {
            return self
                .prefetch_then_idle(bus, 4)
                .and_then(|_| self.write_loc_rmw(bus, dst, sz, v));
        }
        self.prefetch_next(bus)?;
        self.write_loc_rmw(bus, dst, sz, v)
    }

    /// ADDQ/SUBQ `#1-8,<ea>`; on an address register the whole 32 bits, without flags.
    pub(crate) fn op_arith_q<B: Bus, const S: u8, const E: u8>(
        &mut self,
        bus: &mut B,
        op: u16,
        alu: Alu,
    ) -> Result<(), Fault> {
        let sz = Sz::of::<S>();
        let q = match (op >> 9) & 7 {
            0 => 8,
            n => n as u32,
        };
        let (m, r) = field::<E>(op);
        if m == 1 {
            let a = self.an(r as usize);
            let v = match alu {
                Alu::Add => a.wrapping_add(q),
                Alu::Sub => a.wrapping_sub(q),
            };
            self.set_an(r as usize, v);
            // 8 clocks for both sizes: UM Table 8-4, and a Neo Geo BIOS loop timed in FinalBurn Neo. SingleStepTests has 6
            // for .L (`tests/singlestep-expected.md`, "ADDQ.L and SUBQ.L to an address register").
            return self.prefetch_then_idle(bus, 4);
        }
        let dst = self.ea(bus, m, r, sz, false)?;
        let d = self.read_loc(bus, dst, sz)?;
        let v = self.alu(alu, d, q, sz);
        if m == 0 && sz == Sz::L {
            return self
                .prefetch_then_idle(bus, 4)
                .and_then(|_| self.write_loc_rmw(bus, dst, sz, v));
        }
        self.prefetch_next(bus)?;
        self.write_loc_rmw(bus, dst, sz, v)
    }

    /// CMP `<ea>,Dn`.
    pub(crate) fn op_cmp<B: Bus, const S: u8, const E: u8>(
        &mut self,
        bus: &mut B,
        op: u16,
    ) -> Result<(), Fault> {
        let sz = Sz::of::<S>();
        let (m, r) = field::<E>(op);
        let src = self.ea(bus, m, r, sz, false)?;
        let s = self.read_loc(bus, src, sz)?;
        self.alu_sub(self.d[((op >> 9) & 7) as usize], s, 0, sz, false, false);
        self.prefetch_then_idle(bus, if sz == Sz::L { 2 } else { 0 })
    }

    /// CMPA: a word source is sign-extended and compared on 32 bits.
    pub(crate) fn op_cmpa<B: Bus, const S: u8, const E: u8>(
        &mut self,
        bus: &mut B,
        op: u16,
    ) -> Result<(), Fault> {
        let sz = Sz::of::<S>();
        let (m, r) = field::<E>(op);
        let src = self.ea(bus, m, r, sz, false)?;
        let s = self.read_loc(bus, src, sz)?;
        let s = if sz == Sz::W { sext16(s) } else { s };
        self.alu_sub(self.an(((op >> 9) & 7) as usize), s, 0, Sz::L, false, false);
        self.prefetch_then_idle(bus, 2)
    }

    /// CMPM `(Ay)+,(Ax)+`.
    pub(crate) fn op_cmpm<B: Bus>(&mut self, bus: &mut B, op: u16, sz: Sz) -> Result<(), Fault> {
        let src = self.ea(bus, 3, op & 7, sz, false)?;
        let s = self.read_loc(bus, src, sz)?;
        let dst = self.ea(bus, 3, (op >> 9) & 7, sz, false)?;
        let d = self.read_loc(bus, dst, sz)?;
        self.alu_sub(d, s, 0, sz, false, false);
        self.prefetch_next(bus)
    }

    /// CMPI `#imm,<ea>`.
    pub(crate) fn op_cmpi<B: Bus, const S: u8, const E: u8>(
        &mut self,
        bus: &mut B,
        op: u16,
    ) -> Result<(), Fault> {
        let sz = Sz::of::<S>();
        let s = self.immediate(bus, sz)?;
        let (m, r) = field::<E>(op);
        let dst = self.ea(bus, m, r, sz, false)?;
        let d = self.read_loc(bus, dst, sz)?;
        self.alu_sub(d, s, 0, sz, false, false);
        self.prefetch_then_idle(bus, if m == 0 && sz == Sz::L { 2 } else { 0 })
    }

    /// NEG (`0 - d`) and NEGX (`0 - d - X`).
    pub(crate) fn op_neg<B: Bus>(
        &mut self,
        bus: &mut B,
        op: u16,
        sz: Sz,
        extend: bool,
    ) -> Result<(), Fault> {
        let (m, r) = src_field(op);
        let dst = self.ea(bus, m, r, sz, false)?;
        let d = self.read_loc(bus, dst, sz)?;
        let x = if extend { self.x_flag() } else { 0 };
        let v = self.alu_sub(0, d, x, sz, extend, true);
        if m == 0 && sz == Sz::L {
            return self
                .prefetch_then_idle(bus, 2)
                .and_then(|_| self.write_loc_rmw(bus, dst, sz, v));
        }
        self.prefetch_next(bus)?;
        self.write_loc_rmw(bus, dst, sz, v)
    }
}
