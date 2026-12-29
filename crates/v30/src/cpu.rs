//! Registers, memory access, interrupts and the step.

use crate::v35::V35;
use serde::{Deserialize, Serialize};

pub const AW: usize = 0;
pub const CW: usize = 1;
pub const DW: usize = 2;
pub const BW: usize = 3;
pub const SP: usize = 4;
pub const BP: usize = 5;
pub const IX: usize = 6;
pub const IY: usize = 7;

pub const DS1: usize = 0;
pub const PS: usize = 1;
pub const SS: usize = 2;
pub const DS0: usize = 3;

/// What the processor is connected to. Memory addresses have 20 bits.
pub trait Bus {
    fn read8(&mut self, addr: u32) -> u8;
    fn write8(&mut self, addr: u32, value: u8);
    /// A word at any address; the processor makes two byte accesses of one at an odd address.
    fn read16(&mut self, addr: u32) -> u16 {
        u16::from_le_bytes([
            self.read8(addr),
            self.read8(addr.wrapping_add(1) & 0xF_FFFF),
        ])
    }
    fn write16(&mut self, addr: u32, value: u16) {
        let [low, high] = value.to_le_bytes();
        self.write8(addr, low);
        self.write8(addr.wrapping_add(1) & 0xF_FFFF, high);
    }
    /// A byte of the program.
    fn fetch8(&mut self, addr: u32) -> u8 {
        self.read8(addr)
    }
    fn in8(&mut self, port: u16) -> u8;
    fn out8(&mut self, port: u16, value: u8);
    fn in16(&mut self, port: u16) -> u16 {
        u16::from_le_bytes([self.in8(port), self.in8(port.wrapping_add(1))])
    }
    fn out16(&mut self, port: u16, value: u16) {
        let [low, high] = value.to_le_bytes();
        self.out8(port, low);
        self.out8(port.wrapping_add(1), high);
    }
    /// The interrupt acknowledge: the vector number the interrupt controller gives.
    fn interrupt_vector(&mut self) -> u8;
    /// The V35's ports 0 to 2 and T.
    fn port_in(&mut self, _port: u8) -> u8 {
        0xFF
    }
    fn port_out(&mut self, _port: u8, _value: u8) {}
}

/// What a repeat prefix goes on for.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub(crate) enum Repeat {
    CarryClear,
    CarrySet,
    NotZero,
    Zero,
}

/// A repeated instruction that made room for something else before it was done.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub(crate) struct Suspended {
    pub repeat: Repeat,
    pub opcode: u8,
    pub segment: Option<u8>,
    /// Where the program goes on after the last repetition.
    pub next: u16,
    /// Where an interrupt handler returns to: the opcode with one byte for each kind of prefix it has.
    pub again: u16,
}

/// Bytes the prefetch queue holds, and the clocks one of them costs.
const QUEUE: i32 = 6;
const FETCH_CLOCKS: i32 = 2;

/// The processor.
///
/// | NEC | 8086 | | NEC | 8086 |
/// |---|---|---|---|---|
/// | `r[AW]` | AX | | `r[IX]`, `r[IY]` | SI, DI |
/// | `r[BW]`, `r[CW]`, `r[DW]` | BX, CX, DX | | `s[PS]`, `s[SS]` | CS, SS |
/// | `r[SP]`, `r[BP]` | SP, BP | | `s[DS0]`, `s[DS1]` | DS, ES |
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Cpu {
    pub r: [u16; 8],
    pub s: [u16; 4],
    pub ip: u16,
    pub(crate) carry: bool,
    pub(crate) aux: bool,
    pub(crate) overflow: bool,
    pub(crate) sign: bool,
    pub(crate) zero: bool,
    /// The byte the parity flag is the parity of.
    pub(crate) parity: u8,
    pub(crate) trap: bool,
    pub(crate) interrupt: bool,
    pub(crate) down: bool,
    /// The mode flag: 1 is the native mode; on a V35 with a protected program 0 is the mode that decodes it.
    pub(crate) mode: bool,
    /// Stopped by `HALT` until an interrupt comes.
    pub halted: bool,
    /// Where the instruction that ran last began.
    pub last_ip: u16,
    pub(crate) segment: Option<u8>,
    pub(crate) suspended: Option<Suspended>,
    /// No interrupt or trap is taken before the next instruction.
    pub(crate) hold: bool,
    /// The same for the INT pin only: the interrupt enable flag has just been set.
    pub(crate) hold_int: bool,
    /// INT is still looked at once more: POPF or IRET has just cleared the interrupt enable flag.
    pub(crate) enabled: bool,
    /// The instruction that comes is followed by the trap: the trap flag, as it was when the last one ended.
    pub(crate) trapping: bool,
    /// A handler has been entered in this step.
    entered: bool,
    pub(crate) clocks: i32,
    budget: i32,
    queue: i32,
    pub(crate) flush: bool,
    int_line: bool,
    nmi_line: bool,
    nmi_pending: bool,
    /// The level of the POLL pin; `POLL` waits until it is low.
    pub poll: bool,
    /// The on-chip part of a V35; `None` makes the processor a V30.
    pub v35: Option<Box<V35>>,
}

impl Default for Cpu {
    fn default() -> Self {
        Cpu::new()
    }
}

impl Cpu {
    /// A V30 after reset.
    pub fn new() -> Self {
        Cpu {
            r: [0; 8],
            s: [0, 0xFFFF, 0, 0],
            ip: 0,
            carry: false,
            aux: false,
            overflow: false,
            sign: false,
            zero: false,
            parity: 1,
            trap: false,
            interrupt: false,
            down: false,
            mode: true,
            halted: false,
            last_ip: 0,
            segment: None,
            suspended: None,
            hold: false,
            hold_int: false,
            enabled: false,
            trapping: false,
            entered: false,
            clocks: 0,
            budget: 0,
            queue: 0,
            flush: true,
            int_line: false,
            nmi_line: false,
            nmi_pending: false,
            poll: false,
            v35: None,
        }
    }

    /// A V35 after reset. `decode`: the table of a chip with a protected program (the first byte of every instruction is
    /// looked up in it).
    pub fn new_v35(decode: Option<&[u8; 256]>) -> Self {
        let mut cpu = Cpu::new();
        cpu.mode = decode.is_none();
        cpu.v35 = Some(Box::new(V35::new(decode)));
        cpu
    }

    /// Whether the values are ones the processor can hold between two steps, for a state that was loaded: others could
    /// make a step panic or never end.
    pub fn valid(&self) -> bool {
        let segments = [self.segment, self.suspended.and_then(|s| s.segment)];
        segments.iter().flatten().all(|&n| n < 4)
            && (0..=QUEUE).contains(&self.queue)
            && self.v35.as_ref().is_none_or(|v| v.valid())
    }

    pub fn reset(&mut self) {
        let decode = self.v35.take().map(|v| v.decode);
        *self = match decode {
            None => Cpu {
                int_line: self.int_line,
                nmi_line: self.nmi_line,
                poll: self.poll,
                ..Cpu::new()
            },
            Some(d) => {
                let table = d.and_then(|d| <[u8; 256]>::try_from(d).ok());
                Cpu::new_v35(table.as_ref())
            }
        };
    }

    /// The address of the next instruction.
    pub fn pc(&self) -> u32 {
        address(self.s[PS], self.ip)
    }

    /// The program status word.
    pub fn psw(&self) -> u16 {
        let (upper, ones) = match &self.v35 {
            None => (0x7000, 2),
            Some(v) => (
                u16::from(v.bank) << 12,
                v.user_flags | u16::from(v.ibrk) << 1,
            ),
        };
        upper
            | ones
            | u16::from(self.carry)
            | u16::from(self.parity.count_ones() & 1 == 0) << 2
            | u16::from(self.aux) << 4
            | u16::from(self.zero) << 6
            | u16::from(self.sign) << 7
            | u16::from(self.trap) << 8
            | u16::from(self.interrupt) << 9
            | u16::from(self.down) << 10
            | u16::from(self.overflow) << 11
            | u16::from(self.mode) << 15
    }

    pub fn set_psw(&mut self, value: u16) {
        self.set_low_psw(value as u8);
        self.trap = value & 0x100 != 0;
        self.interrupt = value & 0x200 != 0;
        self.down = value & 0x400 != 0;
        self.overflow = value & 0x800 != 0;
        if let Some(v) = &mut self.v35 {
            v.ibrk = value & 2 != 0;
            v.user_flags = value & 0x28;
            self.mode = value & 0x8000 != 0;
        }
    }

    pub(crate) fn set_low_psw(&mut self, value: u8) {
        self.carry = value & 1 != 0;
        self.parity = u8::from(value & 4 == 0);
        self.aux = value & 0x10 != 0;
        self.zero = value & 0x40 != 0;
        self.sign = value & 0x80 != 0;
    }

    /// The INT pin. A level: hold it until the acknowledge.
    pub fn set_int(&mut self, level: bool) {
        self.int_line = level;
        if level {
            self.halted = false;
        }
    }

    /// The NMI pin; its rising edge counts.
    pub fn set_nmi(&mut self, level: bool) {
        if level && !self.nmi_line {
            self.nmi_pending = true;
            self.halted = false;
        }
        self.nmi_line = level;
    }

    /// The V35's INTP0 to INTP2 pins; the active edge counts.
    pub fn set_intp(&mut self, pin: usize, active: bool) {
        if let Some(v) = &mut self.v35 {
            v.set_intp(pin, active);
        }
    }

    /// Runs one instruction, or takes an interrupt and runs the first one of its handler. Returns the clocks it took.
    ///
    /// A repeated instruction stops after the repetition that reaches `budget` clocks and goes on in the next step, so that
    /// interrupts can get in. A halted processor uses up the budget.
    pub fn step<B: Bus>(&mut self, bus: &mut B, budget: i32) -> i32 {
        self.clocks = 0;
        if self.halted && self.v35.as_ref().is_some_and(|v| v.wakes()) {
            self.halted = false;
        }
        if self.halted {
            let spent = budget.max(1);
            self.advance_v35(spent);
            return spent;
        }
        self.last_ip = self.ip;
        let mut taken = 0;
        if self.may_interrupt() {
            self.interrupted(bus);
            // entering a handler costs what the instruction counts say, outside the queue's account
            taken = self.clocks;
            self.clocks = 0;
        }
        self.hold = false;
        self.hold_int = false;
        self.enabled = false;
        self.entered = false;
        let traps = self.trapping;
        self.trapping = false;
        // a trap comes after every repetition of a repeated instruction
        self.budget = if traps { 0 } else { budget - taken };
        let (trap, interrupt) = (self.trap, self.interrupt);
        let opcode = match self.suspended.take() {
            Some(s) => self.resume(bus, s),
            None => self.instruction(bus),
        };
        self.trapping = self.trap;
        if matches!(opcode, 0x9D | 0xCF) {
            // the flags these load come too late for what is decided at their end
            self.enabled = interrupt;
            if opcode == 0x9D {
                self.trapping = trap;
            }
            if traps {
                self.hold_int = !interrupt;
            }
        }
        if traps && !self.hold {
            // an interrupt goes first; with one, the trap after an exception is lost
            let exception = self.entered;
            let interrupted = self.may_interrupt() && self.take_interrupt(bus);
            if !(exception && interrupted) {
                self.enter(bus, 1);
            }
            self.trapping = false;
        }
        let spent = taken + self.clocks + self.queue_wait();
        self.advance_v35(spent);
        spent
    }

    fn advance_v35(&mut self, clocks: i32) {
        if let Some(v) = &mut self.v35 {
            v.advance(clocks);
        }
    }

    /// Whether a repeated instruction may go on.
    pub(crate) fn in_budget(&self) -> bool {
        self.clocks < self.budget
    }

    /// Settles the prefetch queue after an instruction: the bytes it took that were not there yet are fetched in its own
    /// clocks as far as those last, and what is left of them fills the queue. Returns the clocks waited.
    fn queue_wait(&mut self) -> i32 {
        let mut spare = self.clocks;
        let mut wait = 0;
        while self.queue < 0 {
            self.queue += 1;
            if spare > FETCH_CLOCKS {
                spare -= FETCH_CLOCKS;
            } else {
                wait += FETCH_CLOCKS;
            }
        }
        if self.flush {
            self.flush = false;
            self.queue = 0;
        } else {
            self.queue += (spare / FETCH_CLOCKS).clamp(0, QUEUE - self.queue);
        }
        wait
    }

    /// Whether an interrupt that waits would be taken now.
    #[inline]
    pub(crate) fn may_interrupt(&self) -> bool {
        !self.hold && (self.nmi_pending || self.interrupt || self.enabled)
    }

    /// Takes an interrupt between two instructions. When INT comes together with the first trap of a program that has just
    /// set the trap flag, the trap follows at once.
    pub(crate) fn interrupted<B: Bus>(&mut self, bus: &mut B) {
        let both = self.trapping && !self.enabled && !self.nmi_pending;
        if self.take_interrupt(bus) {
            self.trapping = false;
            if both {
                self.enter(bus, 1);
            }
        }
    }

    /// Takes the interrupt that comes first, if there is one.
    pub(crate) fn take_interrupt<B: Bus>(&mut self, bus: &mut B) -> bool {
        if self.nmi_pending {
            self.nmi_pending = false;
            self.enter(bus, 2);
        } else if self.hold_int {
            return false;
        } else if let Some((vector, bank)) = self.v35.as_mut().and_then(|v| v.accept()) {
            match bank {
                Some(bank) => self.switch_bank(bank),
                None => self.enter(bus, vector),
            }
        } else if self.int_line {
            let vector = bus.interrupt_vector();
            self.enter(bus, vector);
        } else {
            return false;
        }
        true
    }

    /// Goes to the handler of a vector.
    pub(crate) fn enter<B: Bus>(&mut self, bus: &mut B, vector: u8) {
        self.clocks += 8;
        self.suspended = None;
        self.entered = true;
        self.enabled = false;
        // the vector is read before anything is pushed
        let at = u32::from(vector) * 4;
        let ip = self.read16_at(bus, at);
        let ps = self.read16_at(bus, at + 2);
        let psw = self.psw();
        self.push(bus, psw);
        self.trap = false;
        self.interrupt = false;
        if let Some(v) = &self.v35 {
            self.mode = v.decode.is_none();
        }
        self.push(bus, self.s[PS]);
        self.push(bus, self.ip);
        self.ip = ip;
        self.s[PS] = ps;
        self.flush = true;
    }

    /// The V35's fast way into a handler: another register bank, with the program status and the return address in it.
    pub(crate) fn switch_bank(&mut self, bank: u8) {
        let psw = self.psw();
        self.trap = false;
        self.interrupt = false;
        self.select_bank(bank);
        let ip = self.ip;
        if let Some(v) = &mut self.v35 {
            self.mode = v.decode.is_none();
            v.set_bank_word(crate::v35::PSW_SAVE, psw);
            v.set_bank_word(crate::v35::PC_SAVE, ip);
            self.ip = v.bank_word(crate::v35::VECTOR_PC);
        }
        self.flush = true;
    }

    /// Makes another bank of the V35's RAM the registers.
    pub(crate) fn select_bank(&mut self, bank: u8) {
        if let Some(v) = &mut self.v35 {
            v.store_registers(&self.r, &self.s);
            v.bank = bank & 7;
            v.load_registers(&mut self.r, &mut self.s);
        }
    }

    // --- memory ---

    #[inline]
    pub(crate) fn fetch<B: Bus>(&mut self, bus: &mut B) -> u8 {
        self.queue -= 1;
        let addr = address(self.s[PS], self.ip);
        self.ip = self.ip.wrapping_add(1);
        bus.fetch8(addr)
    }

    /// The first byte of an instruction, or one after a prefix.
    #[inline]
    pub(crate) fn fetch_opcode<B: Bus>(&mut self, bus: &mut B) -> u8 {
        let byte = self.fetch(bus);
        if self.mode {
            return byte;
        }
        match self.v35.as_ref().and_then(|v| v.decode.as_ref()) {
            Some(table) => table[usize::from(byte)],
            None => byte,
        }
    }

    #[inline]
    pub(crate) fn fetch16<B: Bus>(&mut self, bus: &mut B) -> u16 {
        u16::from_le_bytes([self.fetch(bus), self.fetch(bus)])
    }

    #[inline]
    fn read8_at<B: Bus>(&mut self, bus: &mut B, addr: u32) -> u8 {
        if let Some(v) = &mut self.v35
            && let Some(inside) = v.inside(addr)
        {
            return v.read(bus, inside, &self.r, &self.s);
        }
        bus.read8(addr)
    }

    #[inline]
    fn write8_at<B: Bus>(&mut self, bus: &mut B, addr: u32, value: u8) {
        if let Some(v) = &mut self.v35
            && let Some(inside) = v.inside(addr)
        {
            return v.write(bus, inside, value, &mut self.r, &mut self.s);
        }
        bus.write8(addr, value);
    }

    #[inline]
    fn read16_at<B: Bus>(&mut self, bus: &mut B, addr: u32) -> u16 {
        if self.v35.is_some() {
            let next = addr.wrapping_add(1) & 0xF_FFFF;
            if self
                .v35
                .as_ref()
                .is_some_and(|v| v.inside(addr).is_some() || v.inside(next).is_some())
            {
                return u16::from_le_bytes([self.read8_at(bus, addr), self.read8_at(bus, next)]);
            }
        }
        bus.read16(addr)
    }

    #[inline]
    fn write16_at<B: Bus>(&mut self, bus: &mut B, addr: u32, value: u16) {
        if let Some(v) = &mut self.v35 {
            let next = addr.wrapping_add(1) & 0xF_FFFF;
            if let (0, Some(inside)) = (addr & 1, v.inside(addr))
                && v.write_timer(inside, value)
            {
                return;
            }
            if v.inside(addr).is_some() || v.inside(next).is_some() {
                let [low, high] = value.to_le_bytes();
                self.write8_at(bus, addr, low);
                self.write8_at(bus, next, high);
                return;
            }
        }
        bus.write16(addr, value);
    }

    #[inline]
    pub(crate) fn load8<B: Bus>(&mut self, bus: &mut B, segment: usize, offset: u16) -> u8 {
        self.read8_at(bus, address(self.s[segment], offset))
    }

    #[inline]
    pub(crate) fn store8<B: Bus>(&mut self, bus: &mut B, segment: usize, offset: u16, value: u8) {
        self.write8_at(bus, address(self.s[segment], offset), value);
    }

    /// A word; the one at the last offset of a segment goes on at its first.
    #[inline]
    pub(crate) fn load16<B: Bus>(&mut self, bus: &mut B, segment: usize, offset: u16) -> u16 {
        if offset == 0xFFFF {
            return u16::from_le_bytes([
                self.load8(bus, segment, offset),
                self.load8(bus, segment, 0),
            ]);
        }
        self.read16_at(bus, address(self.s[segment], offset))
    }

    #[inline]
    pub(crate) fn store16<B: Bus>(&mut self, bus: &mut B, segment: usize, offset: u16, value: u16) {
        if offset == 0xFFFF {
            let [low, high] = value.to_le_bytes();
            self.store8(bus, segment, offset, low);
            self.store8(bus, segment, 0, high);
            return;
        }
        self.write16_at(bus, address(self.s[segment], offset), value);
    }

    #[inline]
    pub(crate) fn push<B: Bus>(&mut self, bus: &mut B, value: u16) {
        self.r[SP] = self.r[SP].wrapping_sub(2);
        self.store16(bus, SS, self.r[SP], value);
    }

    #[inline]
    pub(crate) fn pop<B: Bus>(&mut self, bus: &mut B) -> u16 {
        let value = self.load16(bus, SS, self.r[SP]);
        self.r[SP] = self.r[SP].wrapping_add(2);
        value
    }

    #[inline]
    pub(crate) fn byte(&self, n: usize) -> u8 {
        if n < 4 {
            self.r[n] as u8
        } else {
            (self.r[n & 3] >> 8) as u8
        }
    }

    #[inline]
    pub(crate) fn set_byte(&mut self, n: usize, value: u8) {
        let r = &mut self.r[n & 3];
        *r = if n < 4 {
            *r & 0xFF00 | u16::from(value)
        } else {
            *r & 0xFF | u16::from(value) << 8
        };
    }
}

/// A segment and an offset as an address.
#[inline]
pub(crate) fn address(segment: u16, offset: u16) -> u32 {
    (u32::from(segment) << 4).wrapping_add(u32::from(offset)) & 0xF_FFFF
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_processor_with_values_it_cannot_hold_is_not_valid() {
        let suspended = |segment| Suspended {
            repeat: Repeat::Zero,
            opcode: 0xA5,
            segment,
            next: 0,
            again: 0,
        };
        let with = |change: &dyn Fn(&mut Cpu)| {
            let mut cpu = Cpu::new_v35(Some(&[0x90; 256]));
            change(&mut cpu);
            cpu.valid()
        };
        assert!(Cpu::new().valid());
        assert!(with(&|_| {}));
        assert!(with(&|c| c.suspended = Some(suspended(Some(3)))));
        assert!(!with(&|c| c.suspended = Some(suspended(Some(4)))));
        assert!(!with(&|c| c.segment = Some(4)));
        assert!(!with(&|c| c.queue = QUEUE + 1));
        assert!(!with(&|c| c.queue = i32::MIN));
    }
}
