//! The 68020's timing, switched on by `Cpu::timing`: what each access costs comes from the machine (`Bus::access_clocks`).
//! It is an approximation (no prefetch queue, no overlap between instructions), not cycle exactness.

use crate::cpu::{Bus, Cpu, Model, Size};
use serde::{Deserialize, Serialize};

/// The 68020's instruction cache, for timing only: 64 entries of one longword, indexed by A7-A2, tagged with A31-A8 and the
/// supervisor bit. It holds no data (the words always come from the bus), so self-modifying code never sees stale words.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct ICache {
    tags: [[u32; 32]; 2],
    valid: u64,
    /// The longword just fetched whose second word has not been used yet.
    held: Option<u32>,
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
        self.clocks += bus.access_clocks(long, Size::L, false, self.clocks);
        if self.cacr & 3 == 1 {
            self.icache.fill(long, tag);
        }
        if addr & 2 == 0 {
            self.icache.held = Some(long);
        }
    }

    /// The clocks of one data access, added to the instruction's.
    pub(crate) fn charge<B: Bus>(&mut self, bus: &mut B, addr: u32, size: Size, write: bool) {
        self.clocks += if self.timed() {
            bus.access_clocks(addr & self.address_mask, size, write, self.clocks)
        } else {
            4
        };
    }
}
