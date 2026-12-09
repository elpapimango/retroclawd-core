//! The 68020's timing, switched on by `Cpu::timing`: what each access costs comes from the machine (`Bus::access_clocks`).
//! It is an approximation (no prefetch queue, no overlap between instructions), not cycle exactness.

use crate::bus::{Bus, Size};
use crate::cpu::{Cpu, Model};
use serde::{Deserialize, Serialize};

/// The 68020's instruction cache, for timing only: 64 entries of one longword, indexed by A7-A2, tagged with A31-A8 and the
/// supervisor bit. It holds no data (the words always come from the bus), so self-modifying code never sees stale words.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct ICache {
    tags: [[u32; 32]; 2],
    valid: u64,
    /// The longword just fetched whose second word has not been used yet.
    held: Option<u32>,
    /// Clocks of work the following instructions can still do under the last data access.
    tail: u32,
}

/// Longword fetches a taken branch costs beyond the target's own with the cache off (the pipeline refilling; no queue is modelled).
const REFILL_LONGS: u32 = 3;
/// The most work that can run under a data access: half its length, up to this.
const OVERLAP: u32 = 4;

fn bit_field(op: u16) -> bool {
    op >> 12 == 0xE && op & 0x08C0 == 0x08C0
}

/// What an instruction costs besides its bus accesses, in 68020 clocks, measured against the reference (retroclawd's
/// `machines/amiga/docs/hardware-facts.md` CT1); what no probe measured costs 2.
fn execution_clocks(op: u16, taken: bool) -> u32 {
    let mode = (op >> 3) & 7;
    // a memory operand: any mode past the registers but the immediate
    let memory = mode >= 2 && !(mode == 7 && op & 7 == 4);
    match op >> 12 {
        // MOVE and MOVEA: to or from memory they cost their accesses only
        1..=3 if memory || (op >> 6) & 7 >= 2 => 0,
        4 if op & 0xFF80 == 0x4C00 => 4, // MULx.L, DIVx.L (as the reference has them)
        4 if op & 0xFB80 == 0x4880 && mode >= 2 => 0, // MOVEM
        5 if op & 0xF0F8 == 0x50C8 => {
            if taken {
                4
            } else {
                6
            }
        }
        8 if op & 0x00C0 == 0x00C0 => 36,   // DIVU.W, DIVS.W
        0xC if op & 0x00C0 == 0x00C0 => 22, // MULU.W, MULS.W
        0xE if bit_field(op) => 6,
        _ => 2,
    }
}

impl ICache {
    /// Whether the longword at `addr` (a multiple of 4) is cached.
    fn hit(&self, addr: u32, tag: u32) -> bool {
        let i = (addr >> 2) as usize & 63;
        self.valid >> i & 1 != 0 && self.tags[i / 32][i % 32] == tag
    }

    fn fill(&mut self, addr: u32, tag: u32) {
        let i = (addr >> 2) as usize & 63;
        self.tags[i / 32][i % 32] = tag;
        self.valid |= 1 << i;
    }

    /// CACR bit 3 (clear all) and bit 2 (clear the entry CAAR names).
    pub(crate) fn command(&mut self, cacr: u32, caar: u32) {
        if cacr & 8 != 0 {
            self.valid = 0;
        }
        if cacr & 4 != 0 {
            self.valid &= !(1 << ((caar >> 2) & 63));
        }
    }
}

impl Cpu {
    pub(crate) fn timed(&self) -> bool {
        self.timing && self.model == Model::M68020
    }

    /// The clocks of one instruction word at `pc`: nothing from the cache or from the longword just fetched, else one
    /// longword access.
    pub(crate) fn charge_fetch<B: Bus>(&mut self, bus: &mut B, pc: u32) {
        let addr = pc & self.address_mask;
        let long = addr & !3;
        if self.icache.held.take() == Some(long) && addr & 2 != 0 {
            return;
        }
        let tag = long >> 8 | u32::from(self.supervisor()) << 31;
        if self.cacr & 1 != 0 && self.icache.hit(long, tag) {
            return;
        }
        let n = bus.access_clocks(long, Size::Long, false, self.clocks);
        self.clocks += n;
        self.fetch_clocks += n;
        if self.cacr & 3 == 1 {
            self.icache.fill(long, tag);
        }
        if addr & 2 == 0 {
            self.icache.held = Some(long);
        }
    }

    /// Adds an executed instruction's own time to its accesses: execution runs alongside the fetches, so only what they do
    /// not cover is added; a taken branch refills with the cache off.
    pub(crate) fn finish_timing<B: Bus>(&mut self, bus: &mut B) {
        let taken = self.pc != self.fetch_end;
        let mut exec = execution_clocks(self.opcode, taken);
        let hidden = exec.min(self.icache.tail);
        exec -= hidden;
        self.icache.tail -= hidden;
        // a bit field works on its operand while it is still coming in
        if bit_field(self.opcode) {
            exec = exec.saturating_sub(self.data_clocks);
        }
        self.clocks += exec.saturating_sub(self.fetch_clocks);
        if self.data_clocks != 0 {
            self.icache.tail = (self.data_clocks / 2).min(OVERLAP);
        }
        if taken && self.cacr & 1 == 0 {
            let target = self.pc & self.address_mask & !3;
            for i in 0..REFILL_LONGS {
                let a = target.wrapping_add(4 * i) & self.address_mask;
                self.clocks += bus.access_clocks(a, Size::Long, false, self.clocks);
            }
            self.icache.held = None;
        }
    }

    /// The clocks of one data access, added to the instruction's.
    pub(crate) fn charge<B: Bus>(&mut self, bus: &mut B, addr: u32, size: Size, write: bool) {
        if self.timed() {
            let n = bus.access_clocks(addr & self.address_mask, size, write, self.clocks);
            self.clocks += n;
            self.data_clocks = n;
        } else {
            self.clocks += 4;
        }
    }
}
