//! The processor's state, its accesses, exceptions and DMA; the instructions are in `exec`.

use crate::cache::{CCR_ID, CCR_OD, Cache};
use crate::onchip::{After, CHCR_AR, CHCR_IE, CHCR_TB, CHCR_TE, OnChip};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    Byte,
    Word,
    Long,
}

impl Size {
    pub fn bytes(self) -> u32 {
        match self {
            Size::Byte => 1,
            Size::Word => 2,
            Size::Long => 4,
        }
    }

    fn mask(self) -> u32 {
        match self {
            Size::Byte => 0xFF,
            Size::Word => 0xFFFF,
            Size::Long => !0,
        }
    }

    /// How far the value at `addr` stands from the low end of its longword.
    fn shift(self, addr: u32) -> u32 {
        (4 - self.bytes() - (addr & 3)) * 8
    }
}

/// External memory. Addresses are the 29 bits the chip puts out, aligned to the size; values stand in the low bits. `now` is
/// the CPU clock at which the access may begin, and the clock returned is the one at which it is over: the machine adds its
/// waits, and the wait for a bus that somebody else holds, there.
pub trait Bus {
    fn read(&mut self, addr: u32, size: Size, now: u64) -> (u32, u64);
    fn write(&mut self, addr: u32, size: Size, value: u32, now: u64) -> u64;

    /// The 16 bytes of a cache line, or of a 16-byte DMA unit.
    fn read_line(&mut self, addr: u32, now: u64) -> ([u32; 4], u64) {
        let mut line = [0; 4];
        let mut t = now;
        for (a, v) in (addr & !15..).step_by(4).zip(&mut line) {
            (*v, t) = self.read(a, Size::Long, t);
        }
        (line, t)
    }

    /// The level on the interrupt pins IRL3-IRL0, 0 for none.
    fn irl(&mut self) -> u8 {
        0
    }

    /// `run_until` ends after this instruction: the machine has something else to do first.
    fn yields(&mut self) -> bool {
        false
    }

    /// The clock up to which the CPU cannot be interrupted and may run by itself as long as it keeps off the bus: it goes
    /// through delay loops in one step. 0: every turn of them is run.
    fn alone_until(&mut self) -> u64 {
        0
    }

    /// Whether the DMA request pin of the channel asks for a transfer.
    fn dreq(&mut self, _channel: usize, _now: u64) -> bool {
        false
    }
}

const NO_REG: u8 = 0xFF;
/// No instruction starts here.
const NO_FETCH: u32 = 1;
const NEVER: u64 = u64::MAX;
/// DMA units in one go: an endless run of them would keep the machine from its other work.
const DMA_UNITS: u32 = 1 << 16;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Fault {
    #[default]
    None,
    Address,
    DmaAddress,
    Illegal,
    SlotIllegal,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Cpu {
    pub r: [u32; 16],
    /// The address of the next instruction.
    pub pc: u32,
    pub pr: u32,
    pub gbr: u32,
    pub vbr: u32,
    pub mach: u32,
    pub macl: u32,
    pub(crate) t_bit: bool,
    pub(crate) s: bool,
    pub(crate) q: bool,
    pub(crate) m: bool,
    pub(crate) imask: u8,
    /// The CPU's clock: how many cycles have gone by.
    pub t: u64,
    /// SLEEP was run and no interrupt has come since.
    pub sleeping: bool,
    /// The clock at which the bus is done with the last write or DMA unit.
    ext_free: u64,
    /// The multiplier's result is there at this clock.
    pub(crate) mac_ready: u64,
    /// The register the last instruction loaded from memory: using it at once costs a cycle (section 8.5 of the
    /// Programming Manual).
    pub(crate) load_reg: u8,
    /// The extra cycle of a memory access by an instruction in the second half of a longword (its section 8.4.3).
    pub(crate) contend: u64,
    /// No interrupt is taken before the next instruction (table 4.10 of the hardware manual).
    pub(crate) inhibit: bool,
    pub(crate) fault: Fault,
    fetch_addr: u32,
    fetch_data: u32,
    pub(crate) cache: Cache,
    pub(crate) onchip: OnChip,
    /// Level and vector of the highest interrupt request.
    pending: (u8, u8),
    /// The clock at which a timer raises an interrupt.
    next_event: u64,
    dma_on: bool,
    dma_t: u64,
    /// Goes up with everything the CPU does that a loop of plain reads does not: writes, accesses to its own peripherals, DMA
    /// and exceptions. A machine can tell by it that the CPU only waits.
    pub changes: u32,
}

impl Cpu {
    /// `slave`: the pins that make it the second processor on a bus; it shows in BCR1.
    pub fn new(slave: bool) -> Self {
        Self {
            r: [0; 16],
            pc: 0,
            pr: 0,
            gbr: 0,
            vbr: 0,
            mach: 0,
            macl: 0,
            t_bit: false,
            s: false,
            q: false,
            m: false,
            imask: 15,
            t: 0,
            sleeping: false,
            ext_free: 0,
            mac_ready: 0,
            load_reg: NO_REG,
            contend: 0,
            inhibit: false,
            fault: Fault::None,
            fetch_addr: NO_FETCH,
            fetch_data: 0,
            cache: Cache::new(),
            onchip: OnChip::new(slave),
            pending: (0, 0),
            next_event: NEVER,
            dma_on: false,
            dma_t: 0,
            changes: 0,
        }
    }

    /// The power-on reset: PC and stack pointer come from the first two vectors. The clock runs on.
    pub fn reset(&mut self, bus: &mut impl Bus) {
        let t = self.t;
        *self = Self::new(self.onchip.is_slave());
        self.t = t;
        self.ext_free = t;
        self.dma_t = t;
        self.onchip.sync(t);
        self.pc = self.read(bus, 0, Size::Long);
        self.r[15] = self.read(bus, 4, Size::Long);
    }

    pub fn sr(&self) -> u32 {
        u32::from(self.m) << 9
            | u32::from(self.q) << 8
            | u32::from(self.imask) << 4
            | u32::from(self.s) << 1
            | u32::from(self.t_bit)
    }

    pub fn set_sr(&mut self, v: u32) {
        self.m = v & 0x200 != 0;
        self.q = v & 0x100 != 0;
        self.imask = (v >> 4 & 15) as u8;
        self.s = v & 2 != 0;
        self.t_bit = v & 1 != 0;
    }

    /// Goes to another instruction, for a debugger.
    pub fn jump(&mut self, pc: u32) {
        self.pc = pc & !1;
        self.fetch_addr = NO_FETCH;
        self.sleeping = false;
    }

    /// The byte the CPU would see at `addr` without asking the bus, and no side effects: a line of the cache, the cache's data
    /// array, a register on the chip. `None` where the bus answers.
    pub fn peek_cached(&self, addr: u32) -> Option<u8> {
        let byte = |v: u32| v.to_be_bytes()[(addr & 3) as usize];
        match addr >> 29 {
            0 => self.cache.peek(addr).map(byte),
            1 => None,
            3 => Some(byte(self.cache.read_address_array(addr))),
            6 => Some(byte(self.cache.read_data_array(addr))),
            7 if addr == 0xFFFF_FE92 => Some(self.cache.ccr),
            7 if addr >= 0xFFFF_FF00 => {
                Some(byte(self.onchip.clone().read_long(addr & !3, self.t)))
            }
            7 if addr >= 0xFFFF_FE00 => Some(self.onchip.clone().read_byte(addr, self.t)),
            _ => Some(0),
        }
    }

    /// Changes the byte in the cache, if its line is there, after a debugger changed the memory behind it.
    pub fn poke_cached(&mut self, addr: u32, value: u8) {
        self.cache.write(
            addr,
            u32::from(value) << Size::Byte.shift(addr),
            0xFF << Size::Byte.shift(addr),
        );
        self.fetch_addr = NO_FETCH;
    }

    /// Whether nothing inside the chip can break into what the CPU does: no DMA is on and no timer will interrupt.
    pub fn is_quiet(&self) -> bool {
        !self.dma_on && self.next_event == NEVER
    }

    /// Whether a saved state holds together: no clock in it lies far from the CPU's own.
    pub fn is_consistent(&self) -> bool {
        const FAR: u64 = 1 << 40;
        let near = |t: u64| t < self.t.saturating_add(FAR);
        self.t < 1 << 60
            && near(self.ext_free)
            && near(self.mac_ready)
            && near(self.dma_t)
            && near(self.onchip.latest_clock())
            && self.contend < 2
            && self.imask < 16
            && (self.load_reg < 16 || self.load_reg == NO_REG)
            && (self.fetch_addr & 3 == 0 || self.fetch_addr == NO_FETCH)
    }

    // --- external accesses ---------------------------------------------------------------------------------------

    /// Waits for the bus: a write still on its way, or the DMA controller.
    fn acquire(&mut self, bus: &mut impl Bus) {
        if self.dma_on {
            self.run_dma(bus, true);
        }
        self.t = self.t.max(self.ext_free);
    }

    fn ext_read(&mut self, bus: &mut impl Bus, addr: u32, size: Size) -> u32 {
        self.acquire(bus);
        let (v, end) = bus.read(addr & 0x1FFF_FFFF, size, self.t);
        self.t = end;
        self.ext_free = end;
        v
    }

    fn ext_line(&mut self, bus: &mut impl Bus, addr: u32) -> [u32; 4] {
        self.acquire(bus);
        let (v, end) = bus.read_line(addr & 0x1FFF_FFF0, self.t);
        self.t = end;
        self.ext_free = end;
        v
    }

    /// The write goes on by itself once the bus is free for it.
    fn ext_write(&mut self, bus: &mut impl Bus, addr: u32, size: Size, value: u32) {
        self.changes = self.changes.wrapping_add(1);
        self.acquire(bus);
        self.ext_free = bus.write(addr & 0x1FFF_FFFF, size, value & size.mask(), self.t);
    }

    // --- the CPU's view ------------------------------------------------------------------------------------------

    #[inline]
    pub(crate) fn read(&mut self, bus: &mut impl Bus, addr: u32, size: Size) -> u32 {
        self.t += std::mem::take(&mut self.contend);
        if addr & (size.bytes() - 1) != 0 {
            self.fault = Fault::Address;
            return 0;
        }
        match addr >> 29 {
            0 if self.cache.enabled() => {
                let long = match self.cache.read(addr) {
                    Some(v) => v,
                    None if self.cache.ccr & CCR_OD != 0 => {
                        return self.ext_read(bus, addr, size);
                    }
                    None => {
                        let line = self.ext_line(bus, addr);
                        self.cache.fill(addr, line);
                        line[(addr >> 2 & 3) as usize]
                    }
                };
                long >> size.shift(addr) & size.mask()
            }
            0 | 1 => self.ext_read(bus, addr, size),
            3 => self.cache.read_address_array(addr) >> size.shift(addr) & size.mask(),
            6 => self.cache.read_data_array(addr) >> size.shift(addr) & size.mask(),
            7 => self.read_onchip(addr, size),
            _ => 0,
        }
    }

    /// TAS reads the memory itself, not the cache (section 8.5.2).
    pub(crate) fn read_through(&mut self, bus: &mut impl Bus, addr: u32) -> u32 {
        if addr >> 29 == 0 {
            self.t += std::mem::take(&mut self.contend);
            self.ext_read(bus, addr, Size::Byte)
        } else {
            self.read(bus, addr, Size::Byte)
        }
    }

    #[inline]
    pub(crate) fn write(&mut self, bus: &mut impl Bus, addr: u32, size: Size, value: u32) {
        self.t += std::mem::take(&mut self.contend);
        if addr & (size.bytes() - 1) != 0 {
            self.fault = Fault::Address;
            return;
        }
        let shift = size.shift(addr);
        match addr >> 29 {
            0 => {
                if self.cache.enabled() {
                    self.cache.write(addr, value << shift, size.mask() << shift);
                }
                self.ext_write(bus, addr, size, value);
            }
            1 => self.ext_write(bus, addr, size, value),
            2 => self.cache.purge(addr),
            3 => self.cache.write_address_array(addr, value),
            6 => self
                .cache
                .write_data_array(addr, value << shift, size.mask() << shift),
            7 => self.write_onchip(addr, size, value),
            _ => {}
        }
    }

    fn read_onchip(&mut self, addr: u32, size: Size) -> u32 {
        self.changes = self.changes.wrapping_add(1);
        self.t = self.t.max(self.onchip.wait_until(addr)) + OnChip::access_clocks(addr) - 1;
        let v = self.peripheral_read(addr, size);
        self.refresh();
        v
    }

    fn peripheral_read(&mut self, addr: u32, size: Size) -> u32 {
        let ccr = u32::from(self.cache.ccr);
        match size {
            Size::Byte if addr & 0x1FF == 0x92 => ccr,
            Size::Word if addr & 0x1FE == 0x92 => ccr << 8,
            Size::Byte => u32::from(self.onchip.read_byte(addr, self.t)),
            Size::Word => u32::from(self.onchip.read_word(addr, self.t)),
            Size::Long => self.onchip.read_long(addr, self.t),
        }
    }

    fn write_onchip(&mut self, addr: u32, size: Size, value: u32) {
        self.changes = self.changes.wrapping_add(1);
        self.t = self.t.max(self.onchip.wait_until(addr)) + OnChip::access_clocks(addr) - 1;
        self.peripheral_write(addr, size, value);
    }

    fn peripheral_write(&mut self, addr: u32, size: Size, value: u32) {
        match size {
            Size::Byte if addr & 0x1FF == 0x92 => return self.write_ccr(value as u8),
            Size::Word if addr & 0x1FE == 0x92 => return self.write_ccr((value >> 8) as u8),
            _ => {}
        }
        // what the timers did up to now comes before the change
        self.onchip.sync(self.t);
        let after = match size {
            Size::Byte => self.onchip.write_byte(addr, value as u8, self.t),
            Size::Word => self.onchip.write_word(addr, value as u16, self.t),
            Size::Long => self.onchip.write_long(addr, value, self.t),
        };
        if after == After::Update {
            self.refresh();
        }
    }

    fn write_ccr(&mut self, value: u8) {
        self.cache.write_ccr(value);
        self.fetch_addr = NO_FETCH;
    }

    /// Works out again what the peripherals ask for.
    fn refresh(&mut self) {
        self.next_event = self.onchip.sync(self.t);
        self.pending = self.onchip.request();
        let on = self.onchip.dma_enabled(0) || self.onchip.dma_enabled(1);
        if on && !self.dma_on {
            self.dma_t = self.t;
        }
        self.dma_on = on;
    }

    // --- DMA (section 9) -----------------------------------------------------------------------------------------

    /// Runs the units that have begun by now. When the CPU `wants` the bus, a channel in burst mode finishes first.
    fn run_dma(&mut self, bus: &mut impl Bus, wants: bool) {
        for _ in 0..DMA_UNITS {
            if !self.dma_on {
                return;
            }
            let start = self.dma_t.max(self.ext_free);
            let first = if self.onchip.dma_round_robin() {
                usize::from(self.onchip.dma_first & 1)
            } else {
                0
            };
            let ch = [first, first ^ 1].into_iter().find(|&ch| {
                self.onchip.dma_enabled(ch)
                    && (self.onchip.dma[ch].chcr & CHCR_AR != 0
                        || self.onchip.dma[ch].drcr == 0 && bus.dreq(ch, start.min(self.t)))
            });
            let Some(ch) = ch else {
                self.dma_t = self.dma_t.max(self.t);
                return;
            };
            let burst = wants && self.onchip.dma[ch].chcr & CHCR_TB != 0;
            if start > self.t && !burst {
                return;
            }
            self.dma_unit(bus, ch, start);
            self.onchip.dma_first = (ch ^ 1) as u8;
        }
    }

    fn dma_unit(&mut self, bus: &mut impl Bus, ch: usize, start: u64) {
        self.changes = self.changes.wrapping_add(1);
        let c = self.onchip.dma[ch];
        let code = c.chcr >> 10 & 3;
        let (size, step) = match code {
            0 => (Size::Byte, 1),
            1 => (Size::Word, 2),
            2 => (Size::Long, 4),
            _ => (Size::Long, 16),
        };
        if c.sar & (size.bytes() - 1) != 0 || c.dar & (size.bytes() - 1) != 0 {
            self.onchip.dma_address_error();
            self.dma_on = false;
            self.fault = Fault::DmaAddress;
            return;
        }
        let mut t = start;
        if code == 3 {
            let line;
            (line, t) = bus.read_line(c.sar & 0x1FFF_FFF0, t);
            for (i, v) in line.into_iter().enumerate() {
                t = bus.write(
                    (c.dar & 0x1FFF_FFFC).wrapping_add(4 * i as u32) & 0x1FFF_FFFF,
                    size,
                    v,
                    t,
                );
            }
        } else {
            let v;
            if c.sar >> 29 == 7 {
                v = self.peripheral_read(c.sar, size);
                t += OnChip::access_clocks(c.sar);
            } else {
                (v, t) = bus.read(c.sar & 0x1FFF_FFFF, size, t);
            }
            if c.dar >> 29 == 7 {
                self.peripheral_write(c.dar, size, v);
                t += OnChip::access_clocks(c.dar);
            } else {
                t = bus.write(c.dar & 0x1FFF_FFFF, size, v, t);
            }
        }
        let moved = |addr: u32, mode: u32| match mode & 3 {
            1 => addr.wrapping_add(step),
            2 => addr.wrapping_sub(step),
            _ => addr,
        };
        let c = &mut self.onchip.dma[ch];
        // the source always moves on by 16 in 16-byte units (section 9.2.4)
        c.sar = moved(c.sar, if code == 3 { 1 } else { c.chcr >> 12 });
        c.dar = moved(c.dar, c.chcr >> 14);
        let units = if code == 3 { 4 } else { 1 };
        // a count of 0 stands for 2^24; what is left of a last incomplete 16-byte unit is dropped
        let left = if c.tcr == 0 { 1 << 24 } else { c.tcr };
        c.tcr = left.saturating_sub(units);
        self.ext_free = t;
        self.dma_t = t;
        if c.tcr == 0 {
            c.chcr |= CHCR_TE;
            let interrupt = c.chcr & CHCR_IE != 0;
            self.dma_on = self.onchip.dma_enabled(0) || self.onchip.dma_enabled(1);
            if interrupt {
                self.pending = self.onchip.request();
            }
        }
    }

    // --- instructions and exceptions -----------------------------------------------------------------------------

    #[inline]
    pub(crate) fn fetch(&mut self, bus: &mut impl Bus, addr: u32) -> u16 {
        let at = addr & !3;
        if at != self.fetch_addr {
            self.fetch_data = self.fetch_long(bus, at);
            self.fetch_addr = at;
        }
        (self.fetch_data >> (if addr & 2 == 0 { 16 } else { 0 })) as u16
    }

    fn fetch_long(&mut self, bus: &mut impl Bus, addr: u32) -> u32 {
        match addr >> 29 {
            0 if self.cache.enabled() => {
                if let Some(v) = self.cache.read(addr) {
                    return v;
                }
                if self.cache.ccr & CCR_ID != 0 {
                    return self.ext_read(bus, addr, Size::Long);
                }
                let line = self.ext_line(bus, addr);
                self.cache.fill(addr, line);
                line[(addr >> 2 & 3) as usize]
            }
            0 | 1 => self.ext_read(bus, addr, Size::Long),
            6 => self.cache.read_data_array(addr),
            _ => {
                self.fault = Fault::Address;
                0
            }
        }
    }

    /// The instructions after a taken branch are fetched anew.
    #[inline]
    pub(crate) fn go(&mut self, target: u32) {
        self.pc = target;
        self.fetch_addr = NO_FETCH;
        if target & 1 != 0 {
            self.fault = Fault::Address;
        }
    }

    /// Runs one instruction (a delayed branch with the one in its slot), or takes an exception, or sleeps a cycle.
    #[inline]
    pub fn step(&mut self, bus: &mut impl Bus) {
        let irl = bus.irl();
        if irl != self.onchip.irl {
            self.onchip.irl = irl;
            self.pending = self.onchip.request();
        }
        if self.t >= self.next_event {
            self.refresh();
        }
        if self.dma_on {
            self.run_dma(bus, false);
            if self.fault != Fault::None {
                self.sleeping = false;
                return self.take_fault(bus, self.pc);
            }
        }
        if self.pending.0 > self.imask && !self.inhibit {
            let (level, vector) = self.pending;
            self.sleeping = false;
            self.exception(bus, vector.into(), self.pc);
            self.imask = level;
            return;
        }
        self.inhibit = false;
        if self.sleeping {
            self.t += 1;
            return;
        }
        let at = self.pc;
        let op = self.fetch(bus, at);
        self.pc = at.wrapping_add(2);
        if self.fault == Fault::None {
            self.run(bus, op, at);
        }
        if self.fault != Fault::None {
            self.take_fault(bus, at);
        }
    }

    /// Table 4.11: what each exception leaves as the return address.
    #[cold]
    fn take_fault(&mut self, bus: &mut impl Bus, at: u32) {
        let (vector, pc) = match std::mem::take(&mut self.fault) {
            Fault::None => return,
            Fault::Illegal => (4, at),
            // `pc` is the branch's target by then
            Fault::SlotIllegal => (6, self.pc),
            Fault::Address => (9, self.pc),
            Fault::DmaAddress => (10, self.pc),
        };
        self.exception(bus, vector, pc);
        // an address error while stacking: there is nothing sensible left to run
        self.fault = Fault::None;
    }

    pub(crate) fn exception(&mut self, bus: &mut impl Bus, vector: u32, pc: u32) {
        self.contend = 0;
        self.load_reg = NO_REG;
        self.t += 5;
        self.r[15] = self.r[15].wrapping_sub(4);
        self.write(bus, self.r[15], Size::Long, self.sr());
        self.r[15] = self.r[15].wrapping_sub(4);
        self.write(bus, self.r[15], Size::Long, pc);
        let target = self.read(bus, self.vbr.wrapping_add(vector * 4), Size::Long);
        self.t += 3;
        self.go(target);
        // a bad target is found when it is fetched
        self.fault = Fault::None;
    }

    /// Runs until the clock reaches `until`; the last instruction may go past it.
    pub fn run_until(&mut self, bus: &mut impl Bus, until: u64) {
        while self.t < until {
            self.step(bus);
            if self.sleeping {
                let poll = if self.dma_on { self.t + 16 } else { NEVER };
                self.t = self.t.max(until.min(self.next_event).min(poll));
            }
            if bus.yields() {
                return;
            }
        }
    }
}
