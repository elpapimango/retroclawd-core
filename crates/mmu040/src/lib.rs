//! The MC68040's on-chip memory management units, driven by `rc-m68k` (`Model::M68040`).
//!
//! Sources: *MC68040 32-Bit Microprocessor User's Manual* (Motorola), recalled, not scanned: everything here is `[H?]` until a
//! probe on the reference pins it (the tests pin the behaviour as written below, built from page tables by hand). A machine
//! owns an [`Mmu040`] next to its memory, implements [`HasMmu040`] to hand it out, and connects it with `m68k::Bus`:
//!
//! ```ignore
//! impl mmu040::HasMmu040 for Machine {
//!     fn mmu040(&mut self) -> &mut mmu040::Mmu040 { &mut self.mmu }
//! }
//! impl m68k::Bus for Machine {
//!     fn translate(&mut self, addr: u32, fc: m68k::FunctionCode, write: bool) -> Result<u32, m68k::BusFault> {
//!         mmu040::translate(self, addr, fc, write)
//!     }
//!     fn mmu_regs040(&mut self, regs: &m68k::Regs040) { self.mmu.set_regs(regs) }
//!     fn mmu_op040(&mut self, cpu: &mut m68k::Cpu, op: u16) { mmu040::execute(cpu, self, op) }
//!     // read / write: the physical bus, no translation
//! }
//! ```
//!
//! Modelled: TC (enable, 4 KiB or 8 KiB pages), the user and supervisor root pointers (chosen by the function code), the
//! three-level walk (7-bit root and pointer indices, a 6- or 5-bit page index), resident, invalid and indirect descriptors,
//! the used (U) bit in every level and the modified (M) bit of the page descriptor written back on the first write, the
//! write-protect (W, cumulative over the levels) and supervisor (S) checks, the four transparent translation registers
//! (instruction and data, base, mask, S mode, write protect), separate 64-entry instruction and data ATCs, `PFLUSH` in its
//! four forms and `PTEST` (MMUSR). Not modelled: the G bit's effect beyond `PFLUSHN`, cache modes reaching a cache (they are
//! reported in MMUSR), table walk bus errors (they fault the access), write-back and push buffer behaviour of the access
//! fault frame, and cycle counts. The data and instruction ATCs hold entries as the manual's replacement does not matter to
//! software: the oldest entry is replaced.
#![forbid(unsafe_code)]

use m68k::{Bus, BusFault, Cpu, FunctionCode, Regs040, Size};

const TC_E: u32 = 0x8000;
const TC_P: u32 = 0x4000;
const ATC_SIZE: usize = 64;

/// MMUSR bits (from `PTEST`).
pub const MMUSR_B: u32 = 0x800;
pub const MMUSR_G: u32 = 0x400;
pub const MMUSR_S: u32 = 0x80;
pub const MMUSR_M: u32 = 0x10;
pub const MMUSR_W: u32 = 0x4;
pub const MMUSR_T: u32 = 0x2;
pub const MMUSR_R: u32 = 0x1;

/// How a machine hands out its MMU (see the crate documentation).
pub trait HasMmu040 {
    fn mmu040(&mut self) -> &mut Mmu040;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Entry {
    /// The logical page number (address >> page shift).
    page: u32,
    sup: bool,
    instr: bool,
    /// The physical address of the page.
    phys: u32,
    /// Supervisor only, write protected (from any level), modified, global.
    s: bool,
    w: bool,
    m: bool,
    g: bool,
    /// The MMUSR bits the page descriptor contributes: U1 U0 (9:8) and CM (6:5).
    flags: u32,
    /// Where the page descriptor lives (to write M back).
    desc: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Mmu040 {
    regs: Regs040,
    atc: Vec<Entry>,
}

impl Mmu040 {
    pub fn new() -> Self {
        Mmu040::default()
    }

    /// The registers after a `MOVEC` (TC, the transparent translation registers and root pointers). Changing the
    /// translation does not flush the ATC: software does that with `PFLUSH`.
    pub fn set_regs(&mut self, regs: &Regs040) {
        self.regs = *regs;
    }

    pub fn enabled(&self) -> bool {
        self.regs.tc & TC_E != 0
    }

    fn shift(&self) -> u32 {
        if self.regs.tc & TC_P != 0 { 13 } else { 12 }
    }

    pub fn flush_all(&mut self) {
        self.atc.clear();
    }

    fn flush_page(&mut self, addr: u32, sup: bool, global_too: bool) {
        let page = addr >> self.shift();
        self.atc
            .retain(|e| !(e.page == page && e.sup == sup && (global_too || !e.g)));
    }

    /// The transparent translation register that matches, if any (instruction accesses use ITT0/1, data DTT0/1).
    fn transparent(&self, addr: u32, sup: bool, instr: bool) -> Option<u32> {
        let regs = if instr {
            [self.regs.itt0, self.regs.itt1]
        } else {
            [self.regs.dtt0, self.regs.dtt1]
        };
        regs.into_iter().find(|&t| {
            let enabled = t & 0x8000 != 0;
            let mode_ok = match (t >> 13) & 3 {
                0 => !sup,
                1 => sup,
                _ => true,
            };
            let mask = (t >> 16) & 0xFF;
            enabled && mode_ok && ((addr >> 24) ^ (t >> 24)) & !mask & 0xFF == 0
        })
    }

    fn lookup(&self, addr: u32, sup: bool, instr: bool) -> Option<usize> {
        let page = addr >> self.shift();
        self.atc
            .iter()
            .position(|e| e.page == page && e.sup == sup && e.instr == instr)
    }

    fn remember(&mut self, e: Entry) {
        let same = self.atc.iter().filter(|x| x.instr == e.instr).count();
        if same >= ATC_SIZE
            && let Some(i) = self.atc.iter().position(|x| x.instr == e.instr)
        {
            self.atc.remove(i);
        }
        self.atc.push(e);
    }
}

fn is_supervisor(fc: u8) -> bool {
    fc & 4 != 0
}

fn is_instruction(fc: u8) -> bool {
    fc & 3 == 2
}

struct Walked {
    entry: Entry,
}

/// A table descriptor. A refused read gives zero, an invalid descriptor, so the translation fails with a bus error.
fn descriptor<B: Bus>(bus: &mut B, at: u32) -> u32 {
    bus.read(at, Size::Long, FunctionCode::SUPERVISOR_DATA)
        .unwrap_or(0)
}

/// Writes the used or modified bit back; a refused write loses it.
fn set_descriptor<B: Bus>(bus: &mut B, at: u32, value: u32) {
    let _ = bus.write(at, Size::Long, value, FunctionCode::SUPERVISOR_DATA);
}

/// Walks the tables for `addr`: `None` when a descriptor is invalid. The used bits are written back; the modified bit is
/// not (the caller does that for a write).
fn walk<B: Bus + HasMmu040>(bus: &mut B, addr: u32, sup: bool, instr: bool) -> Option<Walked> {
    let (regs, shift) = {
        let m = bus.mmu040();
        (m.regs, m.shift())
    };
    let root = if sup { regs.srp } else { regs.urp };
    let (page_bits, table_mask) = if shift == 13 {
        (5, !0x7Fu32)
    } else {
        (6, !0xFFu32)
    };
    let ri = addr >> 25;
    let pi = (addr >> 18) & 0x7F;
    let gi = (addr >> shift) & ((1 << page_bits) - 1);
    let mut w = false;
    // root and pointer levels
    let mut base = root & !0x1FF;
    for (idx, mask) in [(ri, !0x1FFu32), (pi, table_mask)] {
        let at = base.wrapping_add(idx * 4);
        let d = descriptor(bus, at);
        if d & 3 == 0 {
            return None;
        }
        if d & 8 == 0 {
            set_descriptor(bus, at, d | 8);
        }
        w |= d & 4 != 0;
        base = d & mask;
    }
    let at = base.wrapping_add(gi * 4);
    let mut desc_at = at;
    let mut d = descriptor(bus, at);
    if d & 3 == 2 {
        // indirect: the descriptor holds the address of the page descriptor
        desc_at = d & !3;
        d = descriptor(bus, desc_at);
    }
    if d & 3 == 0 {
        return None;
    }
    if d & 8 == 0 {
        set_descriptor(bus, desc_at, d | 8);
    }
    let page_mask = !((1u32 << shift) - 1);
    Some(Walked {
        entry: Entry {
            page: addr >> shift,
            sup,
            instr,
            phys: d & page_mask,
            s: d & 0x80 != 0,
            w: w || d & 4 != 0,
            m: d & 0x10 != 0,
            g: d & 0x400 != 0,
            flags: d & 0x3E0 & !0x80,
            desc: desc_at,
        },
    })
}

/// The physical address for a logical access, or the fault. Call from the machine's `Bus::translate`.
pub fn translate<B: Bus + HasMmu040>(
    bus: &mut B,
    addr: u32,
    fc: FunctionCode,
    write: bool,
) -> Result<u32, BusFault> {
    let fc = fc.0;
    if fc == 7 {
        return Ok(addr);
    }
    let (sup, instr) = (is_supervisor(fc), is_instruction(fc));
    let cached = {
        let m = bus.mmu040();
        if !m.enabled() {
            return Ok(addr);
        }
        if let Some(t) = m.transparent(addr, sup, instr) {
            return if write && t & 4 != 0 {
                Err(BusFault)
            } else {
                Ok(addr)
            };
        }
        m.lookup(addr, sup, instr).map(|i| (i, m.atc[i], m.shift()))
    };
    let (entry, shift) = match cached {
        Some((_, e, s)) => (e, s),
        None => {
            let shift = bus.mmu040().shift();
            let w = walk(bus, addr, sup, instr).ok_or(BusFault)?;
            bus.mmu040().remember(w.entry);
            (w.entry, shift)
        }
    };
    if (!sup && entry.s) || (write && entry.w) {
        return Err(BusFault);
    }
    if write && !entry.m {
        // the first write to the page: the modified bit goes into the descriptor and the ATC entry
        let d = descriptor(bus, entry.desc);
        set_descriptor(bus, entry.desc, d | 0x10);
        let m = bus.mmu040();
        if let Some(i) = m.lookup(addr, sup, instr) {
            m.atc[i].m = true;
        }
    }
    Ok(entry.phys | (addr & ((1u32 << shift) - 1)))
}

/// `PFLUSH` ($F500-$F51F: `PFLUSHN (An)`, `PFLUSH (An)`, `PFLUSHAN`, `PFLUSHA` by bits 4-3) and `PTEST` ($F548 write,
/// $F568 read, plus the register number). The address register is `cpu.a[op & 7]` and the function code `cpu.dfc`.
/// `PTEST` leaves its result in `cpu.regs040.mmusr`.
pub fn execute<B: Bus + HasMmu040>(cpu: &mut Cpu, bus: &mut B, op: u16) {
    let addr = cpu.a[(op & 7) as usize];
    let fc = cpu.dfc;
    let (sup, instr) = (is_supervisor(fc), is_instruction(fc));
    match op & 0xFFF8 {
        0xF500 => bus.mmu040().flush_page(addr, sup, false),
        0xF508 => bus.mmu040().flush_page(addr, sup, true),
        0xF510 => bus.mmu040().atc.retain(|e| e.g),
        0xF518 => bus.mmu040().flush_all(),
        0xF548 | 0xF568 => {
            let mmusr = ptest(bus, addr, sup, instr);
            cpu.regs040.mmusr = mmusr;
        }
        _ => {}
    }
}

fn ptest<B: Bus + HasMmu040>(bus: &mut B, addr: u32, sup: bool, instr: bool) -> u32 {
    if !bus.mmu040().enabled() {
        return 0;
    }
    if bus.mmu040().transparent(addr, sup, instr).is_some() {
        return MMUSR_T | MMUSR_R;
    }
    let cached = {
        let m = bus.mmu040();
        m.lookup(addr, sup, instr).map(|i| m.atc[i])
    };
    let e = match cached {
        Some(e) => e,
        None => match walk(bus, addr, sup, instr) {
            Some(w) => {
                bus.mmu040().remember(w.entry);
                w.entry
            }
            None => return 0,
        },
    };
    let mut r = (e.phys & 0xFFFF_F000) | MMUSR_R | e.flags;
    if e.g {
        r |= MMUSR_G;
    }
    if e.s {
        r |= MMUSR_S;
    }
    if e.m {
        r |= MMUSR_M;
    }
    if e.w {
        r |= MMUSR_W;
    }
    r
}
