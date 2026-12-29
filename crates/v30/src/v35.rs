//! What the V35 has on its chip beside the processor: 256 bytes of RAM with the register banks, the special function
//! registers, the interrupt controller, two timers and the time base.
//!
//! Register addresses and names are those of NEC's "V25/V35 User's Manual"; an address here is the offset in the 512-byte
//! internal data area (`xxE00` to `xxFFF`), whose place the IDB register sets.

use crate::cpu::Bus;
use serde::{Deserialize, Serialize};

/// Words of a register bank beside the registers.
pub(crate) const VECTOR_PC: usize = 1;
pub(crate) const PSW_SAVE: usize = 2;
pub(crate) const PC_SAVE: usize = 3;

/// The sources of the interrupt controller, in the order that decides between equal priorities.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Interrupt {
    Timer0,
    Timer1,
    Timer2,
    Dma0,
    Dma1,
    Pin0,
    Pin1,
    Pin2,
    SerialError0,
    Receive0,
    Transmit0,
    SerialError1,
    Receive1,
    Transmit1,
    TimeBase,
}

struct Source {
    vector: u8,
    group: usize,
    /// The offset of its interrupt control register.
    control: u16,
}

const fn source(vector: u8, group: usize, control: u16) -> Source {
    Source {
        vector,
        group,
        control,
    }
}

const SOURCES: [Source; 15] = [
    source(28, 0, 0x19C),
    source(29, 0, 0x19D),
    source(30, 0, 0x19E),
    source(20, 1, 0x1AC),
    source(21, 1, 0x1AD),
    source(24, 2, 0x14C),
    source(25, 2, 0x14D),
    source(26, 2, 0x14E),
    source(12, 3, 0x16C),
    source(13, 3, 0x16D),
    source(14, 3, 0x16E),
    source(16, 4, 0x17C),
    source(17, 4, 0x17D),
    source(18, 4, 0x17E),
    source(31, 5, 0x1EC),
];

const TM0: usize = 0x80;
const MD0: usize = 0x82;
const TM1: usize = 0x88;
const MD1: usize = 0x8A;
const TMC0: usize = 0x90;
const TMC1: usize = 0x91;
const FLAG: usize = 0xEA;
const PRC: usize = 0xEB;
const IRQS: usize = 0xEF;
const ISPR: usize = 0xFC;
const IDB: usize = 0xFF;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
struct Timer {
    /// Input clocks until it fires; 0 when it stands.
    left: i64,
    /// Input clocks between firings, 0 for one shot.
    period: i64,
    /// The sources it requests, a bit each.
    requests: u16,
}

impl Timer {
    fn new(clocks: i64, repeats: bool, requests: u16) -> Self {
        Timer {
            left: clocks,
            period: if repeats { clocks } else { 0 },
            requests,
        }
    }
}

/// The most input clocks a timer runs: a full count at the slowest rates.
const LONGEST: i64 = 8 * 128 * 0xFFFF;

/// The on-chip part of the V35.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct V35 {
    /// The table a protected program's opcodes go through.
    pub(crate) decode: Option<Vec<u8>>,
    ram: Vec<u8>,
    /// The special function registers `100` to `1FF`.
    sfr: Vec<u8>,
    /// The register bank in use. Its part of `ram` is stale: the registers are in the processor.
    pub(crate) bank: u8,
    pub(crate) ibrk: bool,
    pub(crate) user_flags: u16,
    pending: u16,
    enabled: u16,
    banked: u16,
    priority: [u8; 6],
    pins: [bool; 3],
    /// Timer 0, its second counter, timer 1, the time base.
    timers: [Timer; 4],
    /// Input clocks to one of the processor's.
    divider: i32,
}

impl V35 {
    pub(crate) fn new(decode: Option<&[u8; 256]>) -> Self {
        let mut v = V35 {
            decode: decode.map(|d| d.to_vec()),
            ram: vec![0; 256],
            sfr: vec![0; 256],
            bank: 7,
            ibrk: true,
            user_flags: 0,
            pending: 0,
            enabled: 0,
            banked: 0,
            priority: [7; 6],
            pins: [false; 3],
            timers: [Timer::default(); 4],
            divider: 8,
        };
        v.sfr[0xE1] = 0xFC;
        v.sfr[0xE8] = 0xFF;
        v.sfr[0xE9] = 0xFF;
        v.sfr[IDB] = 0xFF;
        v.set_processor_control(0x4E);
        v
    }

    /// Whether the values are ones the chip can hold.
    pub(crate) fn valid(&self) -> bool {
        self.decode.as_ref().is_none_or(|d| d.len() == 256)
            && self.ram.len() == 256
            && self.sfr.len() == 256
            && self.bank < 8
            && self.priority.iter().all(|&p| p < 8)
            && matches!(self.divider, 2 | 4 | 8)
            && self
                .timers
                .iter()
                .all(|t| (0..=LONGEST).contains(&t.left) && (0..=LONGEST).contains(&t.period))
    }

    /// Input clocks to one clock of the processor: 2, 4 or 8, by the PRC register.
    pub fn divider(&self) -> i32 {
        self.divider
    }

    /// An interrupt request, as the chip's own parts make it.
    pub fn request(&mut self, source: Interrupt) {
        self.pending |= 1 << source as u16;
    }

    pub(crate) fn set_intp(&mut self, pin: usize, active: bool) {
        if active && !self.pins[pin] {
            self.pending |= (Interrupt::Pin0 as u16..=Interrupt::Pin2 as u16)
                .nth(pin)
                .map_or(0, |b| 1 << b);
        }
        self.pins[pin] = active;
    }

    /// The most urgent request that may interrupt what runs now: its number and its priority.
    fn urgent(&self) -> Option<(usize, u8)> {
        let ready = self.pending & self.enabled;
        if ready == 0 {
            return None;
        }
        let in_service = self.sfr[ISPR].trailing_zeros() as u8;
        SOURCES
            .iter()
            .enumerate()
            .filter(|(i, _)| ready >> i & 1 != 0)
            .map(|(i, s)| (i, self.priority[s.group]))
            .filter(|(_, p)| *p < in_service)
            .min_by_key(|(i, p)| (*p, *i))
    }

    pub(crate) fn wakes(&self) -> bool {
        self.urgent().is_some()
    }

    /// Takes the most urgent request: its vector, and the register bank when it switches to one.
    pub(crate) fn accept(&mut self) -> Option<(u8, Option<u8>)> {
        let (i, priority) = self.urgent()?;
        self.pending &= !(1 << i);
        self.sfr[IRQS] = SOURCES[i].vector;
        self.sfr[ISPR] |= 1 << priority;
        Some((
            SOURCES[i].vector,
            (self.banked >> i & 1 != 0).then_some(priority),
        ))
    }

    /// `FINT`: the most urgent handler is done.
    pub(crate) fn finish(&mut self) {
        let served = self.sfr[ISPR];
        self.sfr[ISPR] = served & served.wrapping_sub(1);
    }

    /// Lets the timers run for so many clocks of the processor.
    pub(crate) fn advance(&mut self, clocks: i32) {
        let input = i64::from(clocks) * i64::from(self.divider);
        for t in &mut self.timers {
            if t.left == 0 {
                continue;
            }
            t.left -= input;
            while t.left <= 0 {
                self.pending |= t.requests;
                if t.period == 0 {
                    t.left = 0;
                    break;
                }
                t.left += t.period;
            }
        }
    }

    // --- the internal data area ---

    /// The offset in the internal data area when an address is in it.
    #[inline]
    pub(crate) fn inside(&self, addr: u32) -> Option<u16> {
        let base = u32::from(self.sfr[IDB]) << 12 | 0xE00;
        let here = addr & 0xF_FE00 == base && (addr & 0x100 != 0 || self.sfr[PRC] & 0x40 != 0);
        (here || addr == 0xF_FFFF).then_some((addr & 0x1FF) as u16)
    }

    /// The word of the current bank an offset is in, when it is one of the processor's registers.
    fn register(&self, offset: u16) -> Option<usize> {
        let word = usize::from(offset >> 1 & 15);
        (offset >> 5 == u16::from(self.bank) && word >= 4).then_some(word)
    }

    pub(crate) fn read<B: Bus>(
        &mut self,
        bus: &mut B,
        offset: u16,
        r: &[u16; 8],
        s: &[u16; 4],
    ) -> u8 {
        if let Some(word) = self.register(offset) {
            let value = if word < 8 { s[7 - word] } else { r[15 - word] };
            return value.to_le_bytes()[usize::from(offset & 1)];
        }
        if offset < 0x100 {
            return self.ram[usize::from(offset)];
        }
        if let Some(i) = SOURCES.iter().position(|s| s.control == offset) {
            // only the first register of a group shows its priority
            let shown = matches!(i, 0 | 3 | 5 | 8..=13);
            let bit = |mask: u16, to: u8| u8::from(mask >> i & 1 != 0) << to;
            let priority = if shown {
                self.priority[SOURCES[i].group]
            } else {
                7
            };
            return bit(self.pending, 7) | bit(!self.enabled, 6) | bit(self.banked, 4) | priority;
        }
        match offset {
            0x100 | 0x110 => bus.port_in((offset >> 4 & 1) as u8 * 2),
            0x108 => {
                let pins = self
                    .pins
                    .iter()
                    .enumerate()
                    .fold(0x0F, |v, (i, p)| if *p { v & !(2 << i) } else { v });
                bus.port_in(1) & 0xF0 | pins
            }
            0x138 => bus.port_in(3),
            0x1EA => self.user_flags as u8,
            _ => self.sfr[usize::from(offset & 0xFF)],
        }
    }

    pub(crate) fn write<B: Bus>(
        &mut self,
        bus: &mut B,
        offset: u16,
        value: u8,
        r: &mut [u16; 8],
        s: &mut [u16; 4],
    ) {
        if let Some(word) = self.register(offset) {
            let register = if word < 8 {
                &mut s[7 - word]
            } else {
                &mut r[15 - word]
            };
            let mut bytes = register.to_le_bytes();
            bytes[usize::from(offset & 1)] = value;
            *register = u16::from_le_bytes(bytes);
            return;
        }
        if offset < 0x100 {
            self.ram[usize::from(offset)] = value;
            return;
        }
        if let Some(i) = SOURCES.iter().position(|s| s.control == offset) {
            let bit = 1 << i;
            let set = |mask: u16, on: bool| if on { mask | bit } else { mask & !bit };
            self.pending = set(self.pending, value & 0x80 != 0);
            self.enabled = set(self.enabled, value & 0x40 == 0);
            // the time base has no bank switching
            self.banked = set(
                self.banked,
                value & 0x10 != 0 && i != Interrupt::TimeBase as usize,
            );
            if matches!(i, 0 | 3 | 5 | 8..=13) {
                self.priority[SOURCES[i].group] = value & 7;
            }
            return;
        }
        let at = usize::from(offset & 0xFF);
        match at {
            0x00 | 0x08 | 0x10 => bus.port_out((at >> 3) as u8, value),
            IRQS | ISPR => {}
            FLAG => self.user_flags = u16::from(value & 0x28),
            PRC => self.set_processor_control(value),
            TMC0 => {
                self.sfr[at] = value;
                self.start_timer0();
            }
            TMC1 => {
                self.sfr[at] = value & 0xC0;
                self.start_timer1();
            }
            _ => self.sfr[at] = value,
        }
    }

    fn word(&self, at: usize) -> u16 {
        u16::from_le_bytes([self.sfr[at], self.sfr[at + 1]])
    }

    fn set_word(&mut self, at: usize, value: u16) {
        self.sfr[at..at + 2].copy_from_slice(&value.to_le_bytes());
    }

    /// A word written to a timer or modulo register. `false` when the offset is none of them.
    pub(crate) fn write_timer(&mut self, offset: u16, value: u16) -> bool {
        let at = usize::from(offset & 0xFF);
        if offset < 0x100 || !matches!(at, TM0 | MD0 | TM1 | MD1) {
            return false;
        }
        let stood = self.word(at) == 0;
        self.set_word(at, value);
        if at == MD1 && stood && value != 0 {
            self.start_timer1();
        }
        true
    }

    fn set_processor_control(&mut self, value: u8) {
        self.sfr[PRC] = value & 0x4F;
        self.divider = match value & 3 {
            0 => 2,
            1 => 4,
            _ => 8,
        };
        let shift = [10, 13, 16, 20][usize::from(value >> 2 & 3)];
        self.timers[3] = Timer::new(
            i64::from(self.divider) << shift,
            true,
            1 << Interrupt::TimeBase as u16,
        );
    }

    fn start_timer0(&mut self) {
        let control = self.sfr[TMC0];
        let divider = i64::from(self.divider);
        let clocks = |count: u16, slow: bool, fast: i64| {
            divider * i64::from(count) * if slow { 128 } else { fast }
        };
        self.timers[0] = Timer::default();
        self.timers[1] = Timer::default();
        if control & 1 != 0 {
            if control & 0x80 != 0 {
                self.timers[0] =
                    Timer::new(clocks(self.word(TM0), control & 0x40 != 0, 12), false, 1);
            }
            if control & 0x20 != 0 {
                self.timers[1] =
                    Timer::new(clocks(self.word(MD0), control & 0x10 != 0, 12), false, 2);
            }
        } else if control & 0x80 != 0 {
            let count = self.word(MD0);
            self.timers[0] = Timer::new(clocks(count, control & 0x40 != 0, 6), true, 1);
            if count != 0 {
                self.set_word(TM0, count);
            }
        }
    }

    fn start_timer1(&mut self) {
        let (control, count) = (self.sfr[TMC1], self.word(MD1));
        self.timers[2] = Timer::default();
        if control & 0x80 != 0 && count != 0 {
            let scale = if control & 0x40 != 0 { 128 } else { 6 };
            // both of timer 1's requests come together
            self.timers[2] = Timer::new(
                i64::from(self.divider) * i64::from(count) * scale,
                true,
                0b110,
            );
            self.set_word(TM1, count);
        }
    }

    // --- register banks ---

    fn bank_offset(&self, word: usize) -> usize {
        usize::from(self.bank) * 32 + word * 2
    }

    pub(crate) fn bank_word(&self, word: usize) -> u16 {
        let at = self.bank_offset(word);
        u16::from_le_bytes([self.ram[at], self.ram[at + 1]])
    }

    pub(crate) fn set_bank_word(&mut self, word: usize, value: u16) {
        let at = self.bank_offset(word);
        self.ram[at..at + 2].copy_from_slice(&value.to_le_bytes());
    }

    pub(crate) fn store_registers(&mut self, r: &[u16; 8], s: &[u16; 4]) {
        for word in 4..16 {
            self.set_bank_word(word, if word < 8 { s[7 - word] } else { r[15 - word] });
        }
    }

    pub(crate) fn load_registers(&self, r: &mut [u16; 8], s: &mut [u16; 4]) {
        for word in 4..16 {
            let value = self.bank_word(word);
            if word < 8 {
                s[7 - word] = value;
            } else {
                r[15 - word] = value;
            }
        }
    }

    /// `BTCLR`: tests a bit of a special function register and clears it. Returns whether it was set.
    pub(crate) fn test_and_clear(&mut self, register: u8, bit: u8) -> bool {
        let at = usize::from(register);
        let mask = 1 << (bit & 7);
        let set = self.sfr[at] & mask != 0;
        self.sfr[at] &= !mask;
        set
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chip_with_values_it_cannot_hold_is_not_valid() {
        let with = |change: &dyn Fn(&mut V35)| {
            let mut v = V35::new(Some(&[0x90; 256]));
            change(&mut v);
            v.valid()
        };
        assert!(with(&|_| {}));
        // the longest a program can set
        assert!(with(&|v| {
            v.set_word(MD0, 0xFFFF);
            v.sfr[TMC0] = 0xC0;
            v.start_timer0();
        }));
        assert!(!with(&|v| v.divider = 0));
        assert!(!with(&|v| v.bank = 8));
        assert!(!with(&|v| v.priority[5] = 8));
        assert!(!with(&|v| v.timers[0].period = -1));
        assert!(!with(&|v| v.timers[0].left = i64::MIN));
        assert!(!with(&|v| v.ram.truncate(255)));
        assert!(!with(&|v| v.sfr.clear()));
        assert!(!with(&|v| v.decode = Some(vec![0])));
    }
}
