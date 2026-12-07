//! The 68020's timing, switched on by `Cpu::timing`: what each access costs comes from the machine (`Bus::access_clocks`).
//! It is an approximation (no prefetch queue, no overlap between instructions), not cycle exactness.

use crate::cpu::{Bus, Cpu, Model, Size};

impl Cpu {
    pub(crate) fn timed(&self) -> bool {
        self.timing && self.model == Model::M68020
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
