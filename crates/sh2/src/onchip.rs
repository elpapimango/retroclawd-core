//! The modules on the SH7604's die behind the addresses `$FFFFFE00-$FFFFFFFF`: division unit (section 10), free-running
//! timer (11), watchdog timer (12), DMA registers (9), interrupt controller (5), and the registers of the parts that are not
//! modelled. Time is the CPU's clock count, handed in by the caller; the timers are brought up to it when they are touched.

use serde::{Deserialize, Serialize};

/// Clocks of a division, and of one that overflows (sections 10.3.1, 10.3.3).
const DIV_CLOCKS: u64 = 39;
const DIV_OVERFLOW_CLOCKS: u64 = 6;

const NEVER: u64 = u64::MAX;

pub(crate) const CHCR_DE: u32 = 0x01;
pub(crate) const CHCR_TE: u32 = 0x02;
pub(crate) const CHCR_IE: u32 = 0x04;
pub(crate) const CHCR_TB: u32 = 0x10;
pub(crate) const CHCR_AR: u32 = 0x200;
const DMAOR_DME: u32 = 0x01;
const DMAOR_NMIF: u32 = 0x02;
pub(crate) const DMAOR_AE: u32 = 0x04;
pub(crate) const DMAOR_PR: u32 = 0x08;

const ICF: u8 = 0x80;
const OCFA: u8 = 0x08;
const OCFB: u8 = 0x04;
const OVF: u8 = 0x02;
const CCLRA: u8 = 0x01;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Channel {
    pub sar: u32,
    pub dar: u32,
    pub tcr: u32,
    pub chcr: u32,
    pub vcr: u32,
    pub drcr: u8,
    /// TE was read as 1, so writing 0 clears it.
    te_seen: bool,
}

/// The free-running timer. `at` is the count of its input clocks up to which `frc` is right.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Frt {
    tier: u8,
    ftcsr: u8,
    /// The flags that were read as 1: only those can be cleared.
    seen: u8,
    frc: u16,
    ocra: u16,
    ocrb: u16,
    tcr: u8,
    tocr: u8,
    icr: u16,
    temp: u8,
    at: u64,
}

impl Frt {
    fn new() -> Self {
        Self {
            tier: 1,
            ftcsr: 0,
            seen: 0,
            frc: 0,
            ocra: 0xFFFF,
            ocrb: 0xFFFF,
            tcr: 0,
            tocr: 0xE0,
            icr: 0,
            temp: 0,
            at: 0,
        }
    }

    /// CPU clocks of one count, as a shift. `None`: the external clock input, which nothing drives.
    fn shift(&self) -> Option<u32> {
        match self.tcr & 3 {
            0 => Some(3),
            1 => Some(5),
            2 => Some(7),
            _ => None,
        }
    }

    /// The first counter value from `frc` on that the compare-clear turns back at.
    fn sync(&mut self, now: u64) {
        let Some(shift) = self.shift() else { return };
        let ticks = now >> shift;
        let mut n = ticks.saturating_sub(self.at);
        self.at = ticks;
        if n == 0 {
            return;
        }
        let clears = self.ftcsr & CCLRA != 0;
        if clears && self.frc <= self.ocra {
            // runs 0..=ocra over and over
            let period = u64::from(self.ocra) + 1;
            let end = u64::from(self.frc) + n;
            if end >= u64::from(self.ocra) {
                self.ftcsr |= OCFA;
            }
            let b = u64::from(self.ocrb);
            if b < period && (end >= b + period || (u64::from(self.frc) < b && b <= end)) {
                self.ftcsr |= OCFB;
            }
            self.frc = (end % period) as u16;
            return;
        }
        let to_wrap = 0x1_0000 - u64::from(self.frc);
        let start = u64::from(self.frc);
        let hit = |v: u16, n: u64| {
            let d = (u64::from(v) + 0x1_0000 - start) & 0xFFFF;
            (if d == 0 { 0x1_0000 } else { d }) <= n
        };
        if clears && n >= to_wrap {
            // past the compare value: up to the overflow first, then as above
            if self.ocrb > self.frc {
                self.ftcsr |= OCFB;
            }
            self.ftcsr |= OVF;
            self.frc = 0;
            n -= to_wrap;
            if self.ocra == 0 {
                self.ftcsr |= OCFA;
            }
            self.at = ticks - n;
            self.sync(now);
            return;
        }
        if hit(self.ocra, n) {
            self.ftcsr |= OCFA;
        }
        if hit(self.ocrb, n) {
            self.ftcsr |= OCFB;
        }
        if n >= to_wrap {
            self.ftcsr |= OVF;
        }
        self.frc = (start + n) as u16;
    }

    /// The clock at which a flag whose interrupt is enabled goes up next.
    fn next_event(&self) -> u64 {
        let Some(shift) = self.shift() else {
            return NEVER;
        };
        let mut ticks = NEVER;
        let start = u64::from(self.frc);
        let clears = self.ftcsr & CCLRA != 0 && self.frc <= self.ocra;
        let mut want = |flag: u8, value: u16| {
            if self.tier & flag == 0 || self.ftcsr & flag != 0 {
                return;
            }
            let d = if clears {
                let period = u64::from(self.ocra) + 1;
                let v = u64::from(value);
                if v >= period {
                    return;
                }
                let d = (v + period - start) % period;
                if d == 0 { period } else { d }
            } else {
                let d = (u64::from(value) + 0x1_0000 - start) & 0xFFFF;
                if d == 0 { 0x1_0000 } else { d }
            };
            ticks = ticks.min(d);
        };
        want(OCFA, self.ocra);
        want(OCFB, self.ocrb);
        if !clears {
            want(OVF, 0);
        }
        if ticks == NEVER {
            NEVER
        } else {
            (self.at + ticks) << shift
        }
    }

    fn read(&mut self, reg: u32) -> u8 {
        match reg {
            0 => self.tier,
            1 => {
                self.seen |= self.ftcsr & 0x8E;
                self.ftcsr
            }
            2 => {
                self.temp = self.frc as u8;
                (self.frc >> 8) as u8
            }
            3 | 9 => self.temp,
            4 | 5 => {
                let v = if self.tocr & 0x10 != 0 {
                    self.ocrb
                } else {
                    self.ocra
                };
                v.to_be_bytes()[reg as usize - 4]
            }
            6 => self.tcr,
            7 => self.tocr,
            _ => {
                self.temp = self.icr as u8;
                (self.icr >> 8) as u8
            }
        }
    }

    fn write(&mut self, reg: u32, v: u8, now: u64) {
        match reg {
            0 => self.tier = v & 0x8E | 1,
            1 => {
                let clear = self.seen & !v & 0x8E;
                self.seen &= !clear;
                self.ftcsr = self.ftcsr & !clear & 0x8E | v & CCLRA;
            }
            2 | 4 => self.temp = v,
            3 => self.frc = u16::from_be_bytes([self.temp, v]),
            5 => {
                let v = u16::from_be_bytes([self.temp, v]);
                if self.tocr & 0x10 != 0 {
                    self.ocrb = v;
                } else {
                    self.ocra = v;
                }
            }
            6 => {
                self.tcr = v & 0x83;
                self.at = now >> self.shift().unwrap_or(0);
            }
            7 => self.tocr = v & 0x13 | 0xE0,
            _ => {}
        }
    }
}

/// The watchdog timer; its watchdog mode only raises its flag (no reset, which the 32X forbids).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Wdt {
    csr: u8,
    count: u8,
    rstcsr: u8,
    seen: bool,
    at: u64,
}

const WDT_OVF: u8 = 0x80;
const WDT_WATCHDOG: u8 = 0x40;
const WDT_ON: u8 = 0x20;

impl Wdt {
    fn shift(&self) -> u32 {
        [1, 6, 7, 8, 9, 10, 12, 13][usize::from(self.csr & 7)]
    }

    fn sync(&mut self, now: u64) {
        let ticks = now >> self.shift();
        let n = ticks.saturating_sub(self.at);
        self.at = ticks;
        if self.csr & WDT_ON == 0 {
            return;
        }
        let end = u64::from(self.count) + n;
        if end > 0xFF {
            if self.csr & WDT_WATCHDOG != 0 {
                self.rstcsr |= 0x80;
            } else {
                self.csr |= WDT_OVF;
            }
        }
        self.count = end as u8;
    }

    fn next_event(&self) -> u64 {
        if self.csr & (WDT_ON | WDT_WATCHDOG | WDT_OVF) == WDT_ON {
            (self.at + 0x100 - u64::from(self.count)) << self.shift()
        } else {
            NEVER
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct OnChip {
    frt: Frt,
    wdt: Wdt,
    pub dma: [Channel; 2],
    dmaor: u32,
    dmaor_seen: u32,
    /// Which channel goes first in round-robin mode.
    pub dma_first: u8,
    dvsr: u32,
    dvdnth: u32,
    dvdntl: u32,
    dvcr: u32,
    vcrdiv: u32,
    /// The clock at which the division unit is done.
    div_ready: u64,
    ipra: u16,
    iprb: u16,
    vcra: u16,
    vcrb: u16,
    vcrc: u16,
    vcrd: u16,
    vcrwdt: u16,
    icr: u16,
    sbycr: u8,
    /// SMR, BRR, SCR, TDR, SSR, RDR.
    sci: [u8; 6],
    /// The bus state controller's eight registers, and the user break controller's area: kept, without effect.
    bsc: [u16; 8],
    ubc: [u16; 32],
    slave: bool,
    /// The level on the external interrupt pins.
    pub irl: u8,
}

/// What an access asks the CPU to do afterwards.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum After {
    Nothing,
    /// Interrupt levels, timers or DMA may have changed.
    Update,
}

impl OnChip {
    pub fn new(slave: bool) -> Self {
        Self {
            frt: Frt::new(),
            wdt: Wdt {
                csr: 0x18,
                rstcsr: 0x1F,
                ..Wdt::default()
            },
            dma: [Channel::default(); 2],
            dmaor: 0,
            dmaor_seen: 0,
            dma_first: 0,
            dvsr: 0,
            dvdnth: 0,
            dvdntl: 0,
            dvcr: 0,
            vcrdiv: 0,
            div_ready: 0,
            ipra: 0,
            iprb: 0,
            vcra: 0,
            vcrb: 0,
            vcrc: 0,
            vcrd: 0,
            vcrwdt: 0,
            icr: 0x8000,
            sbycr: 0,
            sci: [0, 0xFF, 0, 0xFF, 0x84, 0],
            bsc: [0x03F0, 0x00FC, 0xAAFF, 0, 0, 0, 0, 0],
            ubc: [0; 32],
            slave,
            irl: 0,
        }
    }

    pub fn is_slave(&self) -> bool {
        self.slave
    }

    /// The latest of the clocks kept here, for the check of a saved state.
    pub fn latest_clock(&self) -> u64 {
        self.div_ready.max(self.frt.at).max(self.wdt.at)
    }

    /// Whether channel `ch` may transfer (section 9.3.1).
    pub fn dma_enabled(&self, ch: usize) -> bool {
        self.dma[ch].chcr & (CHCR_DE | CHCR_TE) == CHCR_DE
            && self.dmaor & (DMAOR_DME | DMAOR_NMIF | DMAOR_AE) == DMAOR_DME
    }

    pub fn dma_round_robin(&self) -> bool {
        self.dmaor & DMAOR_PR != 0
    }

    pub fn dma_address_error(&mut self) {
        self.dmaor |= DMAOR_AE;
    }

    /// Brings the timers up to `now` and says when one of them raises an interrupt next.
    pub fn sync(&mut self, now: u64) -> u64 {
        self.frt.sync(now);
        self.wdt.sync(now);
        self.frt.next_event().min(self.wdt.next_event())
    }

    /// The highest interrupt request: level and vector number (table 5.4).
    pub fn request(&self) -> (u8, u8) {
        let mut best = (self.irl, 64 + (self.irl >> 1));
        let mut offer = |on: bool, level: u16, vector: u16| {
            let level = (level & 15) as u8;
            if on && level > best.0 {
                best = (level, (vector & 0x7F) as u8);
            }
        };
        offer(self.dvcr & 3 == 3, self.ipra >> 12, self.vcrdiv as u16);
        for d in &self.dma {
            offer(
                d.chcr & (CHCR_TE | CHCR_IE) == CHCR_TE | CHCR_IE,
                self.ipra >> 8,
                d.vcr as u16,
            );
        }
        offer(
            self.wdt.csr & (WDT_OVF | WDT_WATCHDOG) == WDT_OVF,
            self.ipra >> 4,
            self.vcrwdt >> 8,
        );
        let f = self.frt.ftcsr & self.frt.tier;
        offer(f & ICF != 0, self.iprb >> 8, self.vcrc >> 8);
        offer(f & (OCFA | OCFB) != 0, self.iprb >> 8, self.vcrc);
        offer(f & OVF != 0, self.iprb >> 8, self.vcrd >> 8);
        best
    }

    /// Clocks an access to the register takes (Sega's 32X Technical Bulletin 32, as quoted by the 32XDK wiki).
    pub fn access_clocks(addr: u32) -> u64 {
        match addr & 0x1FF {
            0..=0x5F | 0x80..=0x8F => 11,
            0x60..=0x6F | 0x90..=0x9F | 0xE0..=0xEF => 4,
            _ => 3,
        }
    }

    /// The division unit holds an access until it is done (section 10.4.1).
    pub fn wait_until(&self, addr: u32) -> u64 {
        if (0x100..0x140).contains(&(addr & 0x1FF)) {
            self.div_ready
        } else {
            0
        }
    }

    pub fn read_byte(&mut self, addr: u32, now: u64) -> u8 {
        let a = addr & 0x1FF;
        match a {
            0x00..=0x05 => self.sci[a as usize],
            0x10..=0x19 => {
                self.frt.sync(now);
                self.frt.read(a - 0x10)
            }
            0x71 | 0x72 => self.dma[a as usize - 0x71].drcr,
            0x80 | 0x81 | 0x83 => {
                self.wdt.sync(now);
                match a {
                    0x80 => {
                        self.wdt.seen |= self.wdt.csr & WDT_OVF != 0;
                        self.wdt.csr
                    }
                    0x81 => self.wdt.count,
                    _ => self.wdt.rstcsr,
                }
            }
            0x91 => self.sbycr,
            0x60..=0x69 | 0xE0..=0xE5 | 0x140..=0x17F => {
                self.read_word(addr & !1, now).to_be_bytes()[(a & 1) as usize]
            }
            0x100..=0x13F | 0x180..=0x1FF => {
                self.read_long(addr & !3, now).to_be_bytes()[(a & 3) as usize]
            }
            _ => 0,
        }
    }

    pub fn read_word(&mut self, addr: u32, now: u64) -> u16 {
        let a = addr & 0x1FE;
        match a {
            0x60 => self.iprb,
            0x62 => self.vcra,
            0x64 => self.vcrb,
            0x66 => self.vcrc,
            0x68 => self.vcrd,
            0xE0 => self.icr,
            0xE2 => self.ipra,
            0xE4 => self.vcrwdt,
            0x140..=0x17F => self.ubc[(a as usize - 0x140) >> 1],
            0x100..=0x13F | 0x180..=0x1FF => {
                (self.read_long(addr & !3, now) >> (if a & 2 == 0 { 16 } else { 0 })) as u16
            }
            _ => u16::from_be_bytes([self.read_byte(addr, now), self.read_byte(addr | 1, now)]),
        }
    }

    pub fn read_long(&mut self, addr: u32, now: u64) -> u32 {
        let a = addr & 0x1FC;
        match a {
            0x100..=0x13F => match a & 0x1C {
                0x00 => self.dvsr,
                0x04 | 0x14 | 0x1C => self.dvdntl,
                0x08 => self.dvcr,
                0x0C => self.vcrdiv,
                _ => self.dvdnth,
            },
            0x180..=0x19F => {
                let d = &mut self.dma[(a >> 4 & 1) as usize];
                match a & 0xC {
                    0x0 => d.sar,
                    0x4 => d.dar,
                    0x8 => d.tcr,
                    _ => {
                        d.te_seen |= d.chcr & CHCR_TE != 0;
                        d.chcr
                    }
                }
            }
            0x1A0 => self.dma[0].vcr,
            0x1A8 => self.dma[1].vcr,
            0x1B0 => {
                self.dmaor_seen |= self.dmaor & (DMAOR_AE | DMAOR_NMIF);
                self.dmaor
            }
            0x1E0..=0x1FF => {
                let i = (a as usize - 0x1E0) >> 2;
                let v = u32::from(self.bsc[i]);
                if i == 0 && self.slave { v | 0x8000 } else { v }
            }
            0x1A4..=0x1DF => 0,
            _ => {
                u32::from(self.read_word(addr, now)) << 16
                    | u32::from(self.read_word(addr | 2, now))
            }
        }
    }

    pub fn write_byte(&mut self, addr: u32, v: u8, now: u64) -> After {
        let a = addr & 0x1FF;
        match a {
            // the transmitter always reports it is empty and done
            0x04 => self.sci[4] = v & 0x01 | 0x84,
            0x05 => {}
            0x00..=0x03 => self.sci[a as usize] = v,
            0x10..=0x19 => {
                self.frt.sync(now);
                self.frt.write(a - 0x10, v, now);
                return After::Update;
            }
            0x71 | 0x72 => self.dma[a as usize - 0x71].drcr = v & 3,
            0x91 => self.sbycr = v & 0xDF,
            0x60..=0x69 | 0xE0..=0xE5 | 0x140..=0x17F => {
                let old = self.read_word(addr & !1, now);
                let new = if a & 1 == 0 {
                    old & 0x00FF | u16::from(v) << 8
                } else {
                    old & 0xFF00 | u16::from(v)
                };
                return self.write_word(addr & !1, new, now);
            }
            _ => {}
        }
        After::Nothing
    }

    pub fn write_word(&mut self, addr: u32, v: u16, now: u64) -> After {
        let a = addr & 0x1FE;
        match a {
            0x60 => self.iprb = v & 0xFF00,
            0x62 => self.vcra = v & 0x7F7F,
            0x64 => self.vcrb = v & 0x7F7F,
            0x66 => self.vcrc = v & 0x7F7F,
            0x68 => self.vcrd = v & 0x7F00,
            0xE0 => self.icr = v & 0x0101 | 0x8000,
            0xE2 => self.ipra = v & 0xFFF0,
            0xE4 => self.vcrwdt = v & 0x7F7F,
            // section 12.2.4: the high byte says which register the low byte is for
            0x80 => {
                self.wdt.sync(now);
                let low = v as u8;
                match v >> 8 {
                    0xA5 => {
                        let keep =
                            self.wdt.csr & WDT_OVF != 0 && !(self.wdt.seen && low & WDT_OVF == 0);
                        self.wdt.seen &= keep;
                        self.wdt.csr = low & 0x67 | 0x18 | u8::from(keep) << 7;
                        if low & WDT_ON == 0 {
                            self.wdt.count = 0;
                        }
                        self.wdt.at = now >> self.wdt.shift();
                    }
                    0x5A => self.wdt.count = low,
                    _ => {}
                }
            }
            0x82 => match v >> 8 {
                0xA5 => self.wdt.rstcsr &= 0x7F | v as u8,
                0x5A => self.wdt.rstcsr = self.wdt.rstcsr & 0x80 | v as u8 & 0x60 | 0x1F,
                _ => {}
            },
            0x140..=0x17F => self.ubc[(a as usize - 0x140) >> 1] = v,
            0x108 | 0x10A | 0x10C | 0x10E => {
                return self.write_long(addr & !3, u32::from(v), now);
            }
            0x100..=0x13F | 0x180..=0x1FF => return After::Nothing,
            _ => {
                self.write_byte(addr, (v >> 8) as u8, now);
                return self.write_byte(addr | 1, v as u8, now);
            }
        }
        After::Update
    }

    pub fn write_long(&mut self, addr: u32, v: u32, now: u64) -> After {
        let a = addr & 0x1FC;
        match a {
            0x100..=0x13F => match a & 0x1C {
                0x00 => self.dvsr = v,
                0x04 => {
                    self.dvdnth = ((v as i32) >> 31) as u32;
                    self.dvdntl = v;
                    return self.divide(now);
                }
                0x08 => {
                    self.dvcr = v & 3;
                    return After::Update;
                }
                0x0C => self.vcrdiv = v & 0xFFFF,
                0x10 | 0x18 => self.dvdnth = v,
                _ => {
                    self.dvdntl = v;
                    return self.divide(now);
                }
            },
            0x180..=0x19F => {
                let d = &mut self.dma[(a >> 4 & 1) as usize];
                match a & 0xC {
                    0x0 => d.sar = v,
                    0x4 => d.dar = v,
                    0x8 => d.tcr = v & 0xFF_FFFF,
                    _ => {
                        let te = d.chcr & CHCR_TE != 0 && !(d.te_seen && v & CHCR_TE == 0);
                        d.te_seen &= te;
                        d.chcr = v & 0xFFFD | if te { CHCR_TE } else { 0 };
                        return After::Update;
                    }
                }
            }
            0x1A0 => self.dma[0].vcr = v & 0xFF,
            0x1A8 => self.dma[1].vcr = v & 0xFF,
            0x1B0 => {
                let flags = DMAOR_AE | DMAOR_NMIF;
                let clear = self.dmaor_seen & !v & flags;
                self.dmaor_seen &= !clear;
                self.dmaor = self.dmaor & flags & !clear | v & (DMAOR_PR | DMAOR_DME);
                return After::Update;
            }
            // section 7.1.4: the bus state controller takes writes with $A55A above them
            0x1E0..=0x1FF => {
                if v >> 16 == 0xA55A {
                    let i = (a as usize - 0x1E0) >> 2;
                    self.bsc[i] = v as u16 & if i == 0 { 0x1FF7 } else { 0xFFFF };
                }
            }
            0x1A4..=0x1DF => {}
            _ => {
                self.write_word(addr, (v >> 16) as u16, now);
                return self.write_word(addr | 2, v as u16, now);
            }
        }
        After::Nothing
    }

    /// Divides `DVDNTH:DVDNTL` by `DVSR` (section 10.3). On an overflow the quotient is the largest or smallest value,
    /// unless the overflow interrupt is enabled; the remainder register then holds what the steps so far left, for which the
    /// manual gives no value: it is left as it was.
    fn divide(&mut self, now: u64) -> After {
        let dividend = (u64::from(self.dvdnth) << 32 | u64::from(self.dvdntl)) as i64;
        let divisor = i64::from(self.dvsr as i32);
        let quotient = if divisor == 0 {
            None
        } else {
            dividend
                .checked_div(divisor)
                .and_then(|q| i32::try_from(q).ok())
        };
        if let Some(q) = quotient {
            self.dvdnth = (dividend % divisor) as u32;
            self.dvdntl = q as u32;
            self.div_ready = now + DIV_CLOCKS;
            return After::Nothing;
        }
        self.div_ready = now + DIV_OVERFLOW_CLOCKS;
        self.dvcr |= 1;
        if self.dvcr & 2 == 0 {
            self.dvdntl = if (dividend < 0) == (divisor < 0) {
                0x7FFF_FFFF
            } else {
                0x8000_0000
            };
        }
        After::Update
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_divider_gives_quotient_and_remainder_and_saturates() {
        let mut o = OnChip::new(false);
        o.write_long(0xFFFF_FF00, 7u32.wrapping_neg(), 0);
        o.write_long(0xFFFF_FF04, 100, 0);
        assert_eq!(o.read_long(0xFFFF_FF14, 50) as i32, -14);
        assert_eq!(o.read_long(0xFFFF_FF10, 50), 2);
        assert_eq!(o.wait_until(0xFFFF_FF14), 39);
        o.write_long(0xFFFF_FF10, 0x1_0000, 100);
        o.write_long(0xFFFF_FF00, 2, 100);
        o.write_long(0xFFFF_FF14, 0, 100);
        assert_eq!(o.read_long(0xFFFF_FF14, 200), 0x7FFF_FFFF);
        assert_eq!(o.read_long(0xFFFF_FF08, 200), 1);
        assert_eq!(o.wait_until(0xFFFF_FF14), 106);
    }

    #[test]
    fn the_free_running_timer_counts_compares_and_clears() {
        let mut o = OnChip::new(false);
        let at = |n: u64| n * 8;
        o.write_byte(0xFFFF_FE14, 0, 0);
        o.write_byte(0xFFFF_FE15, 9, 0);
        o.write_byte(0xFFFF_FE11, 1, 0);
        assert_eq!(o.read_word(0xFFFF_FE12, at(9)), 9);
        assert_eq!(o.read_byte(0xFFFF_FE11, at(9)), 0x09);
        assert_eq!(o.read_word(0xFFFF_FE12, at(10)), 0);
        // clearing needs the read of the 1 above
        o.write_byte(0xFFFF_FE11, 1, at(10));
        assert_eq!(o.read_byte(0xFFFF_FE11, at(11)), 0x01);
        // no clear on match: it runs to the overflow
        o.write_byte(0xFFFF_FE11, 0, at(11));
        o.read_byte(0xFFFF_FE11, at(65_546));
        assert_eq!(o.read_byte(0xFFFF_FE11, at(65_546)) & OVF, OVF);
    }

    #[test]
    fn an_enabled_timer_interrupt_says_when_it_comes() {
        let mut o = OnChip::new(false);
        o.write_word(0xFFFF_FE60, 0x0500, 0);
        o.write_word(0xFFFF_FE66, 0x0042, 0);
        o.write_byte(0xFFFF_FE14, 1, 0);
        o.write_byte(0xFFFF_FE15, 0, 0);
        o.write_byte(0xFFFF_FE10, 0x08, 0);
        let t = o.sync(0);
        assert_eq!(t, 256 * 8);
        o.sync(t - 1);
        assert_eq!(o.request().0, 0);
        o.sync(t);
        assert_eq!(o.request(), (5, 0x42));
    }

    #[test]
    fn the_watchdog_as_an_interval_timer_interrupts_on_overflow() {
        let mut o = OnChip::new(false);
        o.write_word(0xFFFF_FEE2, 0x0030, 0);
        o.write_word(0xFFFF_FEE4, 0x4500, 0);
        o.write_word(0xFFFF_FE80, 0xA520, 0);
        o.write_word(0xFFFF_FE80, 0x5AF0, 0);
        let t = o.sync(0);
        assert_eq!(t, 16 * 2);
        o.sync(t);
        assert_eq!(o.request(), (3, 0x45));
        o.read_byte(0xFFFF_FE80, t);
        o.write_word(0xFFFF_FE80, 0xA520, t);
        assert_eq!(o.request().0, 0);
    }

    #[test]
    fn the_external_level_wins_a_tie_and_gives_its_auto_vector() {
        let mut o = OnChip::new(false);
        o.ipra = 0x0C00;
        o.dma[1].chcr = CHCR_TE | CHCR_IE;
        o.dma[1].vcr = 0x50;
        assert_eq!(o.request(), (12, 0x50));
        o.irl = 12;
        assert_eq!(o.request(), (12, 70));
        o.irl = 14;
        assert_eq!(o.request(), (14, 71));
        o.irl = 1;
        o.dma[1].chcr = 0;
        assert_eq!(o.request(), (1, 64));
    }
}
