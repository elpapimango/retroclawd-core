//! Logical operations: AND, OR, EOR (register, memory and immediate forms) and NOT (PRM chapter 4).

use crate::bus::Bus;
use crate::m68000::Timing;
use crate::m68000::cpu::{Cpu, Fault};
use crate::m68000::ea::{Loc, field};
use crate::m68000::opcodes::{Logic, Sz};
use crate::m68000::ops::move_::src_field;

fn apply(logic: Logic, d: u32, s: u32) -> u32 {
    match logic {
        Logic::And => d & s,
        Logic::Or => d | s,
        Logic::Eor => d ^ s,
    }
}

impl<T: Timing> Cpu<T> {
    /// AND/OR `<ea>,Dn`.
    pub(crate) fn op_logic<B: Bus, const S: u8, const E: u8>(
        &mut self,
        bus: &mut B,
        op: u16,
        logic: Logic,
    ) -> Result<(), Fault> {
        let sz = Sz::of::<S>();
        let (m, r) = field::<E>(op);
        let src = self.ea(bus, m, r, sz, false)?;
        let s = self.read_loc(bus, src, sz)?;
        let dn = ((op >> 9) & 7) as usize;
        let v = apply(logic, self.d[dn], s) & sz.mask();
        self.d[dn] = (self.d[dn] & !sz.mask()) | v;
        self.set_logic_flags(v, sz);
        let extra = match sz {
            Sz::L if m == 0 || (m == 7 && r == 4) => 4,
            Sz::L => 2,
            _ => 0,
        };
        self.prefetch_then_idle(bus, extra)
    }

    /// AND/OR/EOR `Dn,<ea>`; EOR's destination may be a data register.
    pub(crate) fn op_logic_mem<B: Bus, const S: u8, const E: u8>(
        &mut self,
        bus: &mut B,
        op: u16,
        logic: Logic,
    ) -> Result<(), Fault> {
        let sz = Sz::of::<S>();
        let (m, r) = field::<E>(op);
        let dst = self.ea(bus, m, r, sz, false)?;
        let d = self.read_loc(bus, dst, sz)?;
        let v = apply(logic, d, self.d[((op >> 9) & 7) as usize]) & sz.mask();
        self.set_logic_flags(v, sz);
        self.prefetch_then_idle(bus, if m == 0 && sz == Sz::L { 4 } else { 0 })?;
        self.write_loc_rmw(bus, dst, sz, v)
    }

    /// ANDI/ORI/EORI `#imm,<ea>`.
    pub(crate) fn op_logic_i<B: Bus, const S: u8, const E: u8>(
        &mut self,
        bus: &mut B,
        op: u16,
        logic: Logic,
    ) -> Result<(), Fault> {
        let sz = Sz::of::<S>();
        let s = self.immediate(bus, sz)?;
        let (m, r) = field::<E>(op);
        let dst = self.ea(bus, m, r, sz, false)?;
        let d = self.read_loc(bus, dst, sz)?;
        let v = apply(logic, d, s) & sz.mask();
        self.set_logic_flags(v, sz);
        self.prefetch_then_idle(
            bus,
            if matches!(dst, Loc::D(_)) && sz == Sz::L {
                4
            } else {
                0
            },
        )?;
        self.write_loc_rmw(bus, dst, sz, v)
    }

    pub(crate) fn op_not<B: Bus>(&mut self, bus: &mut B, op: u16, sz: Sz) -> Result<(), Fault> {
        let (m, r) = src_field(op);
        let dst = self.ea(bus, m, r, sz, false)?;
        let v = !self.read_loc(bus, dst, sz)? & sz.mask();
        self.set_logic_flags(v, sz);
        self.prefetch_then_idle(bus, if m == 0 && sz == Sz::L { 2 } else { 0 })?;
        self.write_loc_rmw(bus, dst, sz, v)
    }
}
