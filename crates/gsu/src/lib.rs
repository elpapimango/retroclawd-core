//! The Super FX (GSU-1 and GSU-2), written from Fullsnes ("SNES Cart GSU-n"): the RISC core with its one byte prefetch,
//! prefixes, the 512 byte code cache, the plot unit and the registers the SNES sees at `$3000-$34FF`. The clock counts are
//! the documented ones; the ROM and RAM buffers that let the chip run ahead of a slow access are not modelled.
//!
//! The host gives [`Gsu::run`] the master clocks that went by and the cartridge's memory ([`Mem`]), passes the SNES's accesses
//! to [`Gsu::read`] and [`Gsu::write`], and asks [`Gsu::owns_rom`] and [`Gsu::owns_ram`] before it answers one from the ROM or
//! the RAM itself.
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

const Z: u16 = 1 << 1;
const CY: u16 = 1 << 2;
const S: u16 = 1 << 3;
const OV: u16 = 1 << 4;
const GO: u16 = 1 << 5;
const ALT1: u16 = 1 << 8;
const ALT2: u16 = 1 << 9;
const B: u16 = 1 << 12;
const IRQ: u16 = 1 << 15;
/// The opcode left in the pipeline by `STOP`: the next start runs it before the first one at R15.
const NOP: u8 = 0x01;

/// Serde for fixed-size arrays longer than the 32 elements serde does by itself: a sequence with its length.
mod array {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer, T: Serialize, const N: usize>(
        a: &[T; N],
        s: S,
    ) -> Result<S::Ok, S::Error> {
        a.as_slice().serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>, T: Deserialize<'de>, const N: usize>(
        d: D,
    ) -> Result<[T; N], D::Error> {
        let v = Vec::<T>::deserialize(d)?;
        let n = v.len();
        v.try_into()
            .map_err(|_| serde::de::Error::invalid_length(n, &"an array of the right length"))
    }
}

/// One row of eight pixels waiting to be written to the bitmap.
#[derive(Clone, Copy, Default, Serialize, Deserialize)]
struct Row {
    x: u8,
    y: u8,
    flags: u8,
    pixels: [u8; 8],
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Gsu {
    /// The registers; R15 is the address of the byte in the pipeline.
    pub r: [u16; 16],
    sfr: u16,
    pbr: u8,
    rombr: u8,
    rambr: u8,
    cfgr: u8,
    scbr: u8,
    clsr: u8,
    scmr: u8,
    colr: u8,
    por: u8,
    cbr: u16,
    #[serde(with = "array")]
    cache: [u8; 512],
    cache_valid: u32,
    pipe: u8,
    sreg: u8,
    dreg: u8,
    ramaddr: u16,
    latch: u8,
    row: Row,
    /// Set when the running instruction wrote R15, so that it is not advanced afterwards.
    jumped: bool,
    /// Master clocks the chip may still spend.
    budget: i64,
}

impl Default for Gsu {
    fn default() -> Self {
        Gsu {
            r: [0; 16],
            sfr: 0,
            pbr: 0,
            rombr: 0,
            rambr: 0,
            cfgr: 0,
            scbr: 0,
            clsr: 0,
            scmr: 0,
            colr: 0,
            por: 0,
            cbr: 0,
            cache: [0; 512],
            cache_valid: 0,
            pipe: NOP,
            sreg: 0,
            dreg: 0,
            ramaddr: 0,
            latch: 0,
            row: Row::default(),
            jumped: false,
            budget: 0,
        }
    }
}

/// The cartridge memory the chip reaches. An address past the end wraps to the start.
pub struct Mem<'a> {
    pub rom: &'a [u8],
    pub ram: &'a mut [u8],
}

impl Mem<'_> {
    /// The chip's view of a bank: LoROM in `$00-$3F`, linear in `$40-$5F`, game pak RAM in `$70-$71`.
    fn read(&self, bank: u8, addr: u16) -> u8 {
        let off = match bank & 0x7F {
            0x00..=0x3F => (bank as usize & 0x3F) << 15 | (addr as usize & 0x7FFF),
            0x40..=0x5F => (bank as usize & 0x1F) << 16 | addr as usize,
            0x70..=0x71 => return self.ram_read((bank as usize & 1) << 16 | addr as usize),
            _ => return 0,
        };
        if self.rom.is_empty() {
            0
        } else {
            self.rom[off % self.rom.len()]
        }
    }

    fn ram_read(&self, at: usize) -> u8 {
        if self.ram.is_empty() {
            0
        } else {
            self.ram[at % self.ram.len()]
        }
    }

    fn ram_write(&mut self, at: usize, v: u8) {
        if !self.ram.is_empty() {
            let n = self.ram.len();
            self.ram[at % n] = v;
        }
    }
}

impl Gsu {
    /// Whether the fields a saved state sets are in range.
    pub fn check_state(&self) -> Result<(), String> {
        if self.sreg > 15 || self.dreg > 15 || !(-(1 << 40)..1 << 40).contains(&self.budget) {
            return Err("the Super FX is out of range".to_string());
        }
        Ok(())
    }

    pub fn running(&self) -> bool {
        self.sfr & GO != 0
    }

    /// Whether the chip holds the ROM (the SNES then reads fixed vectors) or the RAM.
    pub fn owns_rom(&self) -> bool {
        self.running() && self.scmr & 0x10 != 0
    }

    pub fn owns_ram(&self) -> bool {
        self.running() && self.scmr & 0x08 != 0
    }

    pub fn irq(&self) -> bool {
        self.sfr & IRQ != 0 && self.cfgr & 0x80 == 0
    }

    /// What the SNES reads from the ROM while the chip holds it.
    pub fn vector_byte(addr: u16) -> u8 {
        let v: u16 = match addr & 0xE {
            0x4 => 0x0104,
            0xA => 0x0108,
            0xE => 0x010C,
            _ => 0x0100,
        };
        (v >> ((addr & 1) * 8)) as u8
    }

    // ---- the SNES side ---------------------------------------------------------------------------------------

    /// A read of `$3000-$34FF`.
    pub fn read(&mut self, addr: u16, open_bus: u8) -> u8 {
        match addr {
            0x3100..=0x32FF => self.cache[(addr - 0x3100) as usize],
            _ => match addr & 0x3F {
                n @ 0x00..=0x1F => (self.r[n as usize / 2] >> ((n & 1) * 8)) as u8,
                0x30 => self.sfr as u8,
                0x31 => {
                    let v = (self.sfr >> 8) as u8;
                    self.sfr &= !IRQ;
                    v
                }
                0x34 => self.pbr,
                0x36 => self.rombr,
                0x3B => 4,
                0x3C => self.rambr,
                0x3E => self.cbr as u8,
                0x3F => (self.cbr >> 8) as u8,
                _ => open_bus,
            },
        }
    }

    /// A write to `$3000-$34FF`.
    pub fn write(&mut self, addr: u16, v: u8) {
        if (0x3100..=0x32FF).contains(&addr) {
            let i = (addr - 0x3100) as usize;
            self.cache[i] = v;
            if i & 15 == 15 {
                self.cache_valid |= 1 << (i >> 4);
            }
            return;
        }
        match addr & 0x3F {
            n @ 0x00..=0x1F => {
                if n & 1 == 0 {
                    self.latch = v;
                } else {
                    self.r[n as usize / 2] = (v as u16) << 8 | self.latch as u16;
                    if n == 0x1F {
                        self.sfr |= GO;
                        self.budget = 0;
                    }
                }
            }
            0x30 => {
                let was = self.running();
                self.sfr = (self.sfr & !0x3E) | (v as u16 & 0x3E);
                if was && !self.running() {
                    self.cbr = 0;
                    self.cache_valid = 0;
                    self.pipe = NOP;
                }
            }
            0x34 => {
                self.pbr = v & 0x7F;
                self.cache_valid = 0;
            }
            0x37 => self.cfgr = v,
            0x38 => self.scbr = v,
            0x39 => self.clsr = v & 1,
            0x3A => self.scmr = v,
            _ => {}
        }
    }

    // ---- running ---------------------------------------------------------------------------------------------

    /// Runs for `clocks` master clocks (21 MHz).
    pub fn run(&mut self, clocks: u64, mem: &mut Mem) {
        if !self.running() {
            self.budget = 0;
            return;
        }
        self.budget += clocks as i64;
        while self.budget > 0 && self.running() {
            self.instruction(mem);
        }
        if !self.running() {
            self.budget = 0;
        }
    }

    /// Runs one instruction; the master clocks it took. 0: the chip is stopped or waits for memory the SNES holds.
    pub fn step(&mut self, mem: &mut Mem) -> u32 {
        if !self.running() {
            return 0;
        }
        let budget = std::mem::take(&mut self.budget);
        self.instruction(mem);
        let used = -self.budget;
        self.budget = budget;
        used as u32
    }

    /// Spends `n` chip cycles (one or two master clocks each).
    fn cycles(&mut self, n: u32) {
        self.budget -= n as i64 * if self.clsr & 1 != 0 { 1 } else { 2 };
    }

    fn mem_cycles(&self) -> u32 {
        if self.clsr & 1 != 0 { 5 } else { 3 }
    }

    /// Whether an access to `bank` must wait for the SNES to hand the memory over.
    fn blocked(&self, bank: u8) -> bool {
        match bank & 0x7F {
            0x70..=0x71 => self.scmr & 0x08 == 0,
            _ => self.scmr & 0x10 == 0,
        }
    }

    fn fetch(&mut self, mem: &Mem, addr: u16) -> u8 {
        let off = addr.wrapping_sub(self.cbr);
        if off < 512 {
            let i = (addr & 0x1FF) as usize;
            if self.cache_valid & (1 << (i >> 4)) == 0 {
                let base = addr & 0xFFF0;
                for k in 0..16 {
                    self.cache[(i & 0x1F0) + k] = mem.read(self.pbr, base.wrapping_add(k as u16));
                }
                self.cache_valid |= 1 << (i >> 4);
                self.cycles(16 * self.mem_cycles());
            }
            self.cycles(1);
            self.cache[i]
        } else {
            self.cycles(self.mem_cycles());
            mem.read(self.pbr, addr)
        }
    }

    /// The byte after the opcode, moving the pipeline on.
    fn imm(&mut self, mem: &Mem) -> u8 {
        let v = self.pipe;
        self.r[15] = self.r[15].wrapping_add(1);
        self.pipe = self.fetch(mem, self.r[15]);
        v
    }

    fn set(&mut self, n: usize, v: u16) {
        self.r[n] = v;
        if n == 15 {
            self.jumped = true;
        }
    }

    fn dst(&mut self, v: u16) {
        self.set(self.dreg as usize, v);
    }

    fn src(&self) -> u16 {
        self.r[self.sreg as usize]
    }

    fn flag(&mut self, f: u16, on: bool) {
        if on {
            self.sfr |= f;
        } else {
            self.sfr &= !f;
        }
    }

    fn sz(&mut self, v: u16) {
        self.flag(Z, v == 0);
        self.flag(S, v & 0x8000 != 0);
    }

    fn result(&mut self, v: u16) {
        self.sz(v);
        self.dst(v);
    }

    fn add(&mut self, a: u16, b: u16, carry: u16) -> u16 {
        let r = a as u32 + b as u32 + carry as u32;
        self.flag(CY, r > 0xFFFF);
        self.flag(OV, !(a ^ b) & (a ^ r as u16) & 0x8000 != 0);
        self.sz(r as u16);
        r as u16
    }

    fn sub(&mut self, a: u16, b: u16, borrow: u16) -> u16 {
        let r = a as i32 - b as i32 - borrow as i32;
        self.flag(CY, r >= 0);
        self.flag(OV, (a ^ b) & (a ^ r as u16) & 0x8000 != 0);
        self.sz(r as u16);
        r as u16
    }

    fn ram_at(&self, addr: u16) -> usize {
        (self.rambr as usize & 1) << 16 | addr as usize
    }

    fn load_word(&mut self, mem: &Mem, addr: u16) -> u16 {
        self.ramaddr = addr;
        self.cycles(2 * self.mem_cycles());
        mem.ram_read(self.ram_at(addr)) as u16 | (mem.ram_read(self.ram_at(addr ^ 1)) as u16) << 8
    }

    fn store_word(&mut self, mem: &mut Mem, addr: u16, v: u16) {
        self.ramaddr = addr;
        self.cycles(self.mem_cycles());
        mem.ram_write(self.ram_at(addr), v as u8);
        mem.ram_write(self.ram_at(addr ^ 1), (v >> 8) as u8);
    }

    fn rom_data(&mut self, mem: &Mem) -> u8 {
        self.cycles(self.mem_cycles());
        mem.read(self.rombr, self.r[14])
    }

    fn color_in(&mut self, c: u8) {
        let mut c = c;
        if self.por & 4 != 0 {
            c = (c & 0xF0) | (c >> 4);
        }
        self.colr = if self.por & 8 != 0 {
            (self.colr & 0xF0) | (c & 0x0F)
        } else {
            c
        };
    }

    // ---- the plot unit ---------------------------------------------------------------------------------------

    fn planes(&self) -> usize {
        match self.scmr & 3 {
            0 => 2,
            3 => 8,
            _ => 4,
        }
    }

    /// Where in the game pak RAM the bytes of the pixel row holding (`x`, `y`) start.
    fn row_addr(&self, x: u8, y: u8) -> usize {
        let (x, y) = (x as usize, y as usize);
        let height = if self.por & 0x10 != 0 {
            3
        } else {
            (self.scmr >> 2 & 1) | (self.scmr >> 4 & 2)
        };
        let tile = match height {
            0 => (x / 8) * 0x10 + y / 8,
            1 => (x / 8) * 0x14 + y / 8,
            2 => (x / 8) * 0x18 + y / 8,
            _ => (y / 128) * 0x200 + (x / 128) * 0x100 + ((y / 8) & 15) * 0x10 + ((x / 8) & 15),
        };
        self.scbr as usize * 0x400 + tile * 8 * self.planes() + (y & 7) * 2
    }

    fn flush(&mut self, mem: &mut Mem) {
        let row = std::mem::take(&mut self.row);
        if row.flags == 0 {
            return;
        }
        let base = self.row_addr(row.x, row.y);
        for plane in 0..self.planes() {
            let at = base + (plane / 2) * 16 + (plane & 1);
            let mut byte = mem.ram_read(at);
            if row.flags != 0xFF {
                self.cycles(self.mem_cycles());
            }
            for i in 0..8 {
                if row.flags & (0x80 >> i) != 0 {
                    byte = (byte & !(0x80 >> i)) | ((row.pixels[i] >> plane & 1) << (7 - i));
                }
            }
            mem.ram_write(at, byte);
            self.cycles(self.mem_cycles());
        }
    }

    fn plot(&mut self, mem: &mut Mem) {
        let (x, y) = (self.r[1] as u8, self.r[2] as u8);
        self.r[1] = self.r[1].wrapping_add(1);
        let planes = self.planes();
        let mut color = self.colr;
        if self.por & 2 != 0 && planes != 8 {
            if (x ^ y) & 1 != 0 {
                color >>= 4;
            }
            color &= 0x0F;
        }
        if self.por & 1 == 0 {
            let mask = match planes {
                2 => 0x03,
                4 => 0x0F,
                _ if self.por & 8 != 0 => 0x0F,
                _ => 0xFF,
            };
            if color & mask == 0 {
                return;
            }
        }
        if self.row.flags != 0 && (self.row.x != x & 0xF8 || self.row.y != y) {
            self.flush(mem);
        }
        let i = (x & 7) as usize;
        self.row.x = x & 0xF8;
        self.row.y = y;
        self.row.flags |= 0x80 >> i;
        self.row.pixels[i] = color;
        if self.row.flags == 0xFF {
            self.flush(mem);
        }
    }

    fn rpix(&mut self, mem: &mut Mem) -> u16 {
        self.flush(mem);
        let (x, y) = (self.r[1] as u8, self.r[2] as u8);
        let base = self.row_addr(x, y);
        let mut c = 0u16;
        for plane in 0..self.planes() {
            let byte = mem.ram_read(base + (plane / 2) * 16 + (plane & 1));
            self.cycles(self.mem_cycles());
            c |= ((byte >> (7 - (x & 7))) as u16 & 1) << plane;
        }
        c
    }

    // ---- instructions ----------------------------------------------------------------------------------------

    fn instruction(&mut self, mem: &mut Mem) {
        // a fetch from memory the SNES still holds stalls the chip
        if self.r[15].wrapping_sub(self.cbr) >= 512 && self.blocked(self.pbr) {
            self.budget = 0;
            return;
        }
        let op = self.pipe;
        self.pipe = self.fetch(mem, self.r[15]);
        self.jumped = false;
        self.execute(op, mem);
        if !self.jumped {
            self.r[15] = self.r[15].wrapping_add(1);
        }
    }

    fn execute(&mut self, op: u8, mem: &mut Mem) {
        let n = (op & 15) as usize;
        let (alt1, alt2) = (self.sfr & ALT1 != 0, self.sfr & ALT2 != 0);
        let b = self.sfr & B != 0;
        match op {
            // branches leave the prefixes standing
            0x05..=0x0F => {
                let d = self.imm(mem) as i8;
                let f = |m: u16| self.sfr & m != 0;
                let take = match op {
                    0x05 => true,
                    0x06 => f(S) == f(OV),
                    0x07 => f(S) != f(OV),
                    0x08 => !f(Z),
                    0x09 => f(Z),
                    0x0A => !f(S),
                    0x0B => f(S),
                    0x0C => !f(CY),
                    0x0D => f(CY),
                    0x0E => !f(OV),
                    _ => f(OV),
                };
                if take {
                    // R15 is the address of the byte in the pipeline, the one after the offset
                    let t = self.r[15].wrapping_add(d as u16);
                    self.set(15, t);
                }
                return;
            }
            0x10..=0x1F if !b => {
                self.dreg = n as u8;
                return;
            }
            0x20..=0x2F => {
                self.sreg = n as u8;
                self.dreg = n as u8;
                self.sfr |= B;
                return;
            }
            0x3D..=0x3F => {
                self.sfr &= !B;
                if op != 0x3E {
                    self.sfr |= ALT1;
                }
                if op != 0x3D {
                    self.sfr |= ALT2;
                }
                return;
            }
            0xB0..=0xBF if !b => {
                self.sreg = n as u8;
                return;
            }
            _ => {}
        }
        match op {
            0x00 => {
                self.flush(mem);
                self.sfr &= !GO;
                self.sfr |= IRQ;
                self.pipe = NOP;
            }
            0x01 => {}
            0x02 => {
                let base = self.r[15] & 0xFFF0;
                if self.cbr != base {
                    self.cbr = base;
                    self.cache_valid = 0;
                }
            }
            0x03 => {
                let v = self.src();
                self.flag(CY, v & 1 != 0);
                self.result(v >> 1);
            }
            0x04 => {
                let v = self.src();
                let r = v << 1 | (self.sfr & CY != 0) as u16;
                self.flag(CY, v & 0x8000 != 0);
                self.result(r);
            }
            0x10..=0x1F => {
                // MOVE Rn, Rs
                let v = self.src();
                self.set(n, v);
            }
            0x30..=0x3B => {
                let addr = self.r[n];
                if alt1 {
                    self.ramaddr = addr;
                    let v = self.src() as u8;
                    self.cycles(self.mem_cycles());
                    mem.ram_write(self.ram_at(addr), v);
                } else {
                    let v = self.src();
                    self.store_word(mem, addr, v);
                }
            }
            0x3C => {
                self.r[12] = self.r[12].wrapping_sub(1);
                self.sz(self.r[12]);
                if self.r[12] != 0 {
                    let t = self.r[13];
                    self.set(15, t);
                }
            }
            0x40..=0x4B => {
                let addr = self.r[n];
                let v = if alt1 {
                    self.ramaddr = addr;
                    self.cycles(self.mem_cycles());
                    mem.ram_read(self.ram_at(addr)) as u16
                } else {
                    self.load_word(mem, addr)
                };
                self.dst(v);
            }
            0x4C => {
                if alt1 {
                    let v = self.rpix(mem);
                    self.result(v);
                } else {
                    self.plot(mem);
                }
            }
            0x4D => {
                let v = self.src().rotate_left(8);
                self.result(v);
            }
            0x4E => {
                if alt1 {
                    self.por = self.src() as u8 & 0x1F;
                } else {
                    self.color_in(self.src() as u8);
                }
            }
            0x4F => {
                let v = !self.src();
                self.result(v);
            }
            0x50..=0x5F => {
                let a = self.src();
                let v = if alt2 { n as u16 } else { self.r[n] };
                let c = if alt1 { (self.sfr & CY != 0) as u16 } else { 0 };
                let r = self.add(a, v, c);
                self.dst(r);
            }
            0x60..=0x6F => {
                let a = self.src();
                if alt1 && alt2 {
                    // CMP keeps the registers
                    self.sub(a, self.r[n], 0);
                } else {
                    let v = if alt2 { n as u16 } else { self.r[n] };
                    let c = if alt1 { (self.sfr & CY == 0) as u16 } else { 0 };
                    let r = self.sub(a, v, c);
                    self.dst(r);
                }
            }
            0x70 => {
                let v = (self.r[7] & 0xFF00) | (self.r[8] >> 8);
                self.flag(S, v & 0x8080 != 0);
                self.flag(OV, v & 0xC0C0 != 0);
                self.flag(CY, v & 0xE0E0 != 0);
                self.flag(Z, v & 0xF0F0 != 0);
                self.dst(v);
            }
            0x71..=0x7F => {
                let v = if alt2 { n as u16 } else { self.r[n] };
                let r = self.src() & if alt1 { !v } else { v };
                self.result(r);
            }
            0x80..=0x8F => {
                let a = self.src() as u8;
                let v = if alt2 { n as u16 } else { self.r[n] } as u8;
                let r = if alt1 {
                    a as u16 * v as u16
                } else {
                    (a as i8 as i16 * v as i8 as i16) as u16
                };
                if self.cfgr & 0x20 == 0 {
                    self.cycles(1);
                }
                self.result(r);
            }
            0x90 => {
                let (addr, v) = (self.ramaddr, self.src());
                self.store_word(mem, addr, v);
            }
            0x91..=0x94 => self.r[11] = self.r[15].wrapping_add(n as u16),
            0x95 => {
                let v = self.src() as i8 as u16;
                self.result(v);
            }
            0x96 => {
                let v = self.src();
                self.flag(CY, v & 1 != 0);
                let r = if alt1 && v == 0xFFFF {
                    0
                } else {
                    (v as i16 >> 1) as u16
                };
                self.result(r);
            }
            0x97 => {
                let v = self.src();
                let r = v >> 1 | ((self.sfr & CY != 0) as u16) << 15;
                self.flag(CY, v & 1 != 0);
                self.result(r);
            }
            0x98..=0x9D => {
                if alt1 {
                    let target = self.src();
                    self.pbr = self.r[n] as u8 & 0x7F;
                    self.cbr = target & 0xFFF0;
                    self.cache_valid = 0;
                    self.set(15, target);
                } else {
                    let t = self.r[n];
                    self.set(15, t);
                }
            }
            0x9E => {
                let v = self.src() & 0xFF;
                self.flag(Z, v == 0);
                self.flag(S, v & 0x80 != 0);
                self.dst(v);
            }
            0x9F => {
                let p = (self.src() as i16 as i32 * self.r[6] as i16 as i32) as u32;
                self.cycles(if self.cfgr & 0x20 != 0 { 3 } else { 7 });
                if alt1 {
                    self.set(4, p as u16);
                }
                let r = (p >> 16) as u16;
                self.flag(CY, p & 0x8000 != 0);
                self.result(r);
            }
            0xA0..=0xAF => {
                if alt1 {
                    let addr = (self.imm(mem) as u16) << 1;
                    let v = self.load_word(mem, addr);
                    self.set(n, v);
                } else if alt2 {
                    let addr = (self.imm(mem) as u16) << 1;
                    let v = self.r[n];
                    self.store_word(mem, addr, v);
                } else {
                    let v = self.imm(mem) as i8 as u16;
                    self.set(n, v);
                }
            }
            0xB0..=0xBF => {
                // MOVES Rd, Rn
                let v = self.r[n];
                self.flag(OV, v & 0x80 != 0);
                self.result(v);
            }
            0xC0 => {
                let v = self.src() >> 8;
                self.flag(Z, v == 0);
                self.flag(S, v & 0x80 != 0);
                self.dst(v);
            }
            0xC1..=0xCF => {
                let v = if alt2 { n as u16 } else { self.r[n] };
                let a = self.src();
                let r = if alt1 { a ^ v } else { a | v };
                self.result(r);
            }
            0xD0..=0xDE => {
                let v = self.r[n].wrapping_add(1);
                self.r[n] = v;
                self.sz(v);
            }
            0xDF => {
                if alt1 && alt2 {
                    self.rombr = self.src() as u8 & 0x7F;
                } else if alt2 {
                    self.rambr = self.src() as u8 & 1;
                } else {
                    let v = self.rom_data(mem);
                    self.color_in(v);
                }
            }
            0xE0..=0xEE => {
                let v = self.r[n].wrapping_sub(1);
                self.r[n] = v;
                self.sz(v);
            }
            0xEF => {
                let v = self.rom_data(mem);
                let s = self.src();
                let r = match (alt1, alt2) {
                    (false, false) => v as u16,
                    (true, false) => (s & 0x00FF) | (v as u16) << 8,
                    (false, true) => (s & 0xFF00) | v as u16,
                    (true, true) => v as i8 as u16,
                };
                self.dst(r);
            }
            0xF0..=0xFF => {
                let lo = self.imm(mem) as u16;
                let hi = self.imm(mem) as u16;
                let word = hi << 8 | lo;
                if alt1 {
                    let v = self.load_word(mem, word);
                    self.set(n, v);
                } else if alt2 {
                    let v = self.r[n];
                    self.store_word(mem, word, v);
                } else {
                    self.set(n, word);
                }
            }
            _ => {}
        }
        self.sfr &= !(ALT1 | ALT2 | B);
        self.sreg = 0;
        self.dreg = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs `code` (placed at `$00:8000`, ending in `STOP`) until the chip stops.
    fn run(code: &[u8]) -> (Gsu, Vec<u8>) {
        let mut rom = vec![0u8; 0x8000];
        rom[..code.len()].copy_from_slice(code);
        let mut ram = vec![0u8; 0x10000];
        let mut g = Gsu::default();
        g.write(0x303A, 0x18);
        g.write(0x301E, 0x00);
        g.write(0x301F, 0x80);
        g.run(
            100_000,
            &mut Mem {
                rom: &rom,
                ram: &mut ram,
            },
        );
        assert!(!g.running(), "the program did not stop");
        (g, ram)
    }

    #[test]
    fn a_loop_adds_and_the_delay_slot_runs() {
        // IWT R12,#5; MOVE R13,R15; (loop) INC R1; LOOP; INC R2; STOP; NOP
        let (g, _) = run(&[0xFC, 5, 0, 0x2F, 0x1D, 0xD1, 0x3C, 0xD2, 0x00, 0x01]);
        assert_eq!((g.r[1], g.r[2]), (5, 5));
        assert!(g.sfr & IRQ != 0);
    }

    #[test]
    fn words_at_odd_addresses_swap() {
        // IWT R0,#$1234; IWT R1,#$0011; STW (R1); STOP; NOP
        let (_, ram) = run(&[0xF0, 0x34, 0x12, 0xF1, 0x11, 0x00, 0x31, 0x00, 0x01]);
        assert_eq!((ram[0x11], ram[0x10]), (0x34, 0x12));
    }

    #[test]
    fn a_plotted_pixel_reaches_the_bit_planes() {
        // IBT R0,#3; COLOR; IBT R1,#9; IBT R2,#1; PLOT; RPIX (flushes); STOP; NOP
        let (_, ram) = run(&[
            0xA0, 3, 0x4E, 0xA1, 9, 0xA2, 1, 0x4C, 0x3D, 0x4C, 0x00, 0x01,
        ]);
        // two planes, 128 lines: column 1 starts at tile 16
        assert_eq!((ram[16 * 16 + 2], ram[16 * 16 + 3]), (0x40, 0x40));
    }
}
