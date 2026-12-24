//! The SA-1, written from Fullsnes ("SNES Cart SA-1"): a second 65C816 (`rc-w65c816`) at 10.74 MHz with 2 KB of its own RAM,
//! the super MMC, the battery RAM with its bitmap view, DMA with the two character conversions, the multiply / divide unit, the
//! variable length bit reader, the timer and the interrupts both ways. Both processors reach the memories without waiting for
//! each other.
//!
//! The host gives [`Sa1::run`] the master clocks that went by and the cartridge's memory ([`Mem`]), passes the SNES's accesses to
//! the cartridge to [`Sa1::snes_read`] and [`Sa1::snes_write`], and takes the interrupt line from [`Sa1::irq`].
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use w65c816::{Bus, Cpu};

const IRAM: usize = 0x800;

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

/// Everything but the processor: the 2 KB of RAM, the registers and the units behind them.
#[derive(Clone, Serialize, Deserialize)]
pub struct Io {
    #[serde(with = "array")]
    iram: [u8; IRAM],
    /// The write registers `$2200-$22FF` as last written.
    #[serde(with = "array")]
    regs: [u8; 256],
    // interrupt flags
    snes_irq: bool,
    chdma_irq: bool,
    cpu_irq: bool,
    cpu_nmi: bool,
    nmi_edge: bool,
    timer_irq: bool,
    dma_irq: bool,
    // arithmetic
    ma: u16,
    mb: u16,
    mr: u64,
    overflow: bool,
    // variable length
    vbit: u64,
    // timer, in dots
    h: u16,
    v: u16,
    h_latch: u16,
    v_latch: u16,
    dot_clocks: u64,
    /// The character conversion running: 1 or 2, else 0.
    convert: u8,
    line2: u8,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Sa1 {
    pub cpu: Cpu,
    pub io: Io,
    budget: i64,
}

/// The cartridge memory both processors reach. An address past the end wraps to the start.
pub struct Mem<'a> {
    pub rom: &'a [u8],
    /// The battery RAM.
    pub bw: &'a mut [u8],
}

impl Default for Io {
    fn default() -> Self {
        let mut regs = [0u8; 256];
        regs[0x00] = 0x20;
        regs[0x20] = 0;
        regs[0x21] = 1;
        regs[0x22] = 2;
        regs[0x23] = 3;
        regs[0x28] = 0xFF;
        Io {
            iram: [0; IRAM],
            regs,
            snes_irq: false,
            chdma_irq: false,
            cpu_irq: false,
            cpu_nmi: false,
            nmi_edge: false,
            timer_irq: false,
            dma_irq: false,
            ma: 0,
            mb: 0,
            mr: 0,
            overflow: false,
            vbit: 0,
            h: 0,
            v: 0,
            h_latch: 0,
            v_latch: 0,
            dot_clocks: 0,
            convert: 0,
            line2: 0,
        }
    }
}

impl Default for Sa1 {
    fn default() -> Self {
        Sa1 {
            cpu: Cpu::new(),
            io: Io::default(),
            budget: 0,
        }
    }
}

fn byte_of(mem: &[u8], at: usize) -> u8 {
    if mem.is_empty() {
        0
    } else {
        mem[at % mem.len()]
    }
}

fn put(mem: &mut [u8], at: usize, v: u8) {
    if !mem.is_empty() {
        let n = mem.len();
        mem[at % n] = v;
    }
}

impl Io {
    fn reg16(&self, at: usize) -> u16 {
        self.regs[at] as u16 | (self.regs[at + 1] as u16) << 8
    }

    fn reg24(&self, at: usize) -> u32 {
        self.reg16(at) as u32 | (self.regs[at + 2] as u32) << 16
    }

    /// The ROM offset behind a bus address, through the super MMC.
    fn rom_offset(&self, bank: u8, addr: u16) -> Option<usize> {
        match bank {
            0x00..=0x3F | 0x80..=0xBF if addr >= 0x8000 => {
                let area = ((bank >> 7) * 2 + (bank >> 5 & 1)) as usize;
                let r = self.regs[0x20 + area];
                let block = if r & 0x80 != 0 { r as usize & 7 } else { area };
                Some(block << 20 | (bank as usize & 0x1F) << 15 | (addr as usize & 0x7FFF))
            }
            0xC0..=0xFF => {
                let r = self.regs[0x20 + (bank as usize >> 4 & 3)];
                Some((r as usize & 7) << 20 | (bank as usize & 0x0F) << 16 | addr as usize)
            }
            _ => None,
        }
    }

    fn rom_byte(&self, rom: &[u8], bank: u8, addr: u16) -> Option<u8> {
        let off = self.rom_offset(bank, addr)?;
        Some(byte_of(rom, off))
    }

    fn iram_write(&mut self, at: usize, v: u8, mask: u8) {
        if mask & (1 << (at >> 8 & 7)) != 0 {
            self.iram[at & (IRAM - 1)] = v;
        }
    }

    fn bw_write(&self, bw: &mut [u8], at: usize, v: u8, enabled: bool) {
        if bw.is_empty() {
            return;
        }
        let at = at % bw.len();
        let protected = 256usize << (self.regs[0x28] & 15);
        if enabled || at >= protected {
            bw[at] = v;
        }
    }

    /// The bitmap view: each address is one 2 or 4 bit pixel of the battery RAM, the lowest bits leftmost.
    fn bitmap(&self, at: usize) -> (usize, u32, u8) {
        if self.regs[0x3F] & 0x80 != 0 {
            (at / 4, (at as u32 & 3) * 2, 0x03)
        } else {
            (at / 2, (at as u32 & 1) * 4, 0x0F)
        }
    }

    fn bitmap_read(&self, bw: &[u8], at: usize) -> u8 {
        let (byte, shift, mask) = self.bitmap(at);
        byte_of(bw, byte) >> shift & mask
    }

    fn bitmap_write(&self, bw: &mut [u8], at: usize, v: u8) {
        let (byte, shift, mask) = self.bitmap(at);
        let old = byte_of(bw, byte);
        put(bw, byte, old & !(mask << shift) | (v & mask) << shift);
    }

    // ---- registers -------------------------------------------------------------------------------------------

    fn status_for_snes(&self) -> u8 {
        let scnt = self.regs[0x09];
        (scnt & 0x5F) | (self.chdma_irq as u8) << 5 | (self.snes_irq as u8) << 7
    }

    fn status_for_sa1(&self) -> u8 {
        (self.regs[0x00] & 0x0F)
            | (self.cpu_nmi as u8) << 4
            | (self.dma_irq as u8) << 5
            | (self.timer_irq as u8) << 6
            | (self.cpu_irq as u8) << 7
    }

    fn var_data(&self, rom: &[u8]) -> u16 {
        let at = (self.vbit / 8) as usize;
        // the address is one on the bus, translated by the MMC like the DMA's source
        let word = (0..3).fold(0u32, |w, i| {
            let a = at + i;
            let b = self.rom_byte(rom, (a >> 16) as u8, a as u16);
            w | (b.unwrap_or(0) as u32) << (8 * i)
        });
        (word >> (self.vbit & 7)) as u16
    }

    fn var_advance(&mut self) {
        let n = (self.regs[0x58].wrapping_sub(1) & 0x0F) as u64 + 1;
        self.vbit = (self.vbit + n) & 0x7FF_FFFF;
    }

    fn read_reg(&mut self, rom: &[u8], addr: u16, open: u8) -> u8 {
        match addr {
            0x2300 => self.status_for_snes(),
            0x2301 => self.status_for_sa1(),
            0x2302 => {
                self.h_latch = self.h;
                self.v_latch = self.v;
                self.h_latch as u8
            }
            0x2303 => (self.h_latch >> 8) as u8,
            0x2304 => self.v_latch as u8,
            0x2305 => (self.v_latch >> 8) as u8,
            0x2306..=0x230A => (self.mr >> (8 * (addr - 0x2306))) as u8,
            0x230B => (self.overflow as u8) << 7,
            0x230C => self.var_data(rom) as u8,
            0x230D => {
                let v = (self.var_data(rom) >> 8) as u8;
                if self.regs[0x58] & 0x80 != 0 {
                    self.var_advance();
                }
                v
            }
            0x230E => 1,
            _ => open,
        }
    }

    fn arithmetic(&mut self) {
        let mode = self.regs[0x50] & 3;
        let a = self.ma as i16 as i64;
        match mode {
            0 => self.mr = (a * self.mb as i16 as i64) as u32 as u64,
            1 => {
                let d = self.mb as i64;
                let (q, r) = if d == 0 {
                    (0, 0)
                } else {
                    (a.div_euclid(d), a.rem_euclid(d))
                };
                self.mr = (q as u16 as u64) | (r as u16 as u64) << 16;
                self.ma = 0;
            }
            _ => {
                // a 40 bit signed sum
                let old = ((self.mr << 24) as i64) >> 24;
                let sum = old + a * self.mb as i16 as i64;
                self.overflow = !(-(1i64 << 39)..(1i64 << 39)).contains(&sum);
                self.mr = sum as u64 & 0xFF_FFFF_FFFF;
            }
        }
        self.mb = 0;
    }

    fn normal_dma(&mut self, mem: &mut Mem) {
        let dcnt = self.regs[0x30];
        let count = self.reg16(0x38) as u32;
        let src = self.reg24(0x32);
        let dst = self.reg24(0x35) as usize;
        for i in 0..count {
            let v = match dcnt & 3 {
                0 => {
                    let a = src.wrapping_add(i);
                    self.rom_byte(mem.rom, (a >> 16) as u8, a as u16)
                        .unwrap_or(0)
                }
                1 => byte_of(mem.bw, (src + i) as usize),
                _ => self.iram[(src + i) as usize & (IRAM - 1)],
            };
            if dcnt & 4 != 0 {
                put(mem.bw, dst + i as usize, v);
            } else {
                self.iram[(dst + i as usize) & (IRAM - 1)] = v;
            }
        }
        self.dma_irq = true;
    }

    /// Bits per pixel of the character conversion.
    fn depth(&self) -> usize {
        match self.regs[0x31] & 3 {
            0 => 8,
            1 => 4,
            _ => 2,
        }
    }

    /// Character conversion 1: the SNES reads the bitmap at SDA as if it were tiles.
    fn converted(&self, bw: &[u8], at: usize) -> u8 {
        let bpp = self.depth();
        let width = 1usize << (self.regs[0x31] >> 2 & 7).min(5);
        let start = self.reg24(0x32) as usize & 0x3FFFF;
        let off = at.wrapping_sub(start) & 0x3FFFF;
        let size = 8 * bpp;
        let (tile, byte) = (off / size, off % size);
        let row = (byte % 16) / 2;
        let plane = (byte / 16) * 2 + (byte & 1);
        let line = start + ((tile / width) * 8 + row) * width * bpp;
        let mut out = 0;
        for x in 0..8 {
            let bit = (tile % width * 8 + x) * bpp;
            let pixel = byte_of(bw, line + bit / 8) >> (bit % 8);
            out |= (pixel >> plane & 1) << (7 - x);
        }
        out
    }

    /// Character conversion 2: eight pixels of the register file become one tile row in I-RAM.
    fn convert_row(&mut self, first: usize) {
        let bpp = self.depth();
        let size = 8 * bpp;
        let line = self.line2 as usize;
        let base = (self.reg16(0x35) as usize & (IRAM - 1) & !(size * 2 - 1))
            + (line >> 3) * size
            + (line & 7) * 2;
        for plane in 0..bpp {
            let mut b = 0;
            for x in 0..8 {
                b |= (self.regs[0x40 + first + x] >> plane & 1) << (7 - x);
            }
            self.iram[(base + (plane / 2) * 16 + (plane & 1)) & (IRAM - 1)] = b;
        }
        self.line2 = (self.line2 + 1) & 15;
    }

    /// A write to `$2200-$22FF` by either side.
    fn write_reg(&mut self, cpu: &mut Cpu, mem: &mut Mem, addr: u16, v: u8) {
        let i = (addr & 0xFF) as usize;
        let old = self.regs[i];
        self.regs[i] = v;
        match i {
            0x00 => {
                if v & 0x80 != 0 {
                    self.cpu_irq = true;
                }
                if v & 0x10 != 0 {
                    self.cpu_nmi = true;
                    self.nmi_edge = true;
                }
                if old & 0x20 != 0 && v & 0x20 == 0 {
                    let mut bus = Sa1Bus {
                        io: self,
                        mem,
                        spent: 0,
                    };
                    cpu.reset(&mut bus);
                }
            }
            0x02 => {
                if v & 0x80 != 0 {
                    self.snes_irq = false;
                }
                if v & 0x20 != 0 {
                    self.chdma_irq = false;
                }
            }
            0x09 => {
                if v & 0x80 != 0 {
                    self.snes_irq = true;
                }
            }
            0x0B => {
                if v & 0x80 != 0 {
                    self.cpu_irq = false;
                }
                if v & 0x40 != 0 {
                    self.timer_irq = false;
                }
                if v & 0x20 != 0 {
                    self.dma_irq = false;
                }
                if v & 0x10 != 0 {
                    self.cpu_nmi = false;
                }
            }
            0x11 => {
                self.h = 0;
                self.v = 0;
                self.dot_clocks = 0;
            }
            0x30 => {
                if v & 0x80 == 0 {
                    self.convert = 0;
                    self.line2 = 0;
                } else if v & 0x30 == 0x20 {
                    self.convert = 2;
                    self.line2 = 0;
                }
            }
            0x31 => {
                if v & 0x80 != 0 && self.convert == 1 {
                    self.convert = 0;
                }
            }
            0x36 | 0x37 => {
                let dcnt = self.regs[0x30];
                if dcnt & 0x80 == 0 {
                } else if dcnt & 0x20 != 0 {
                    if dcnt & 0x10 != 0 && i == 0x36 {
                        self.convert = 1;
                        self.chdma_irq = true;
                    }
                } else if (dcnt & 4 == 0 && i == 0x36) || (dcnt & 4 != 0 && i == 0x37) {
                    self.normal_dma(mem);
                }
            }
            0x47 | 0x4F => {
                if self.convert == 2 {
                    self.convert_row(i - 0x47);
                }
            }
            0x50 => {
                if v & 2 != 0 {
                    self.mr = 0;
                    self.overflow = false;
                }
            }
            0x51 => self.ma = (self.ma & 0xFF00) | v as u16,
            0x52 => self.ma = (self.ma & 0x00FF) | (v as u16) << 8,
            0x53 => self.mb = (self.mb & 0xFF00) | v as u16,
            0x54 => {
                self.mb = (self.mb & 0x00FF) | (v as u16) << 8;
                self.arithmetic();
            }
            0x58 => {
                if v & 0x80 == 0 {
                    self.var_advance();
                }
            }
            0x5B => self.vbit = self.reg24(0x59) as u64 * 8,
            _ => {}
        }
    }

    fn timer(&mut self, clocks: u64) {
        self.dot_clocks += clocks;
        let linear = self.regs[0x10] & 0x80 != 0;
        let (width, height) = if linear { (512, 512) } else { (341, 262) };
        let (hen, ven) = (self.regs[0x10] & 1 != 0, self.regs[0x10] & 2 != 0);
        let (hc, vc) = (self.reg16(0x12) & 0x1FF, self.reg16(0x14) & 0x1FF);
        while self.dot_clocks >= 4 {
            self.dot_clocks -= 4;
            self.h += 1;
            if self.h >= width {
                self.h = 0;
                self.v = (self.v + 1) % height;
            }
            let hit = match (hen, ven) {
                (false, false) => false,
                (true, false) => self.h == hc,
                (false, true) => self.h == 0 && self.v == vc,
                (true, true) => self.h == hc && self.v == vc,
            };
            if hit {
                self.timer_irq = true;
            }
        }
    }
}

/// The SA-1's view of the cartridge.
struct Sa1Bus<'a, 'm> {
    io: &'a mut Io,
    mem: &'a mut Mem<'m>,
    /// Master clocks used.
    spent: u64,
}

impl Bus for Sa1Bus<'_, '_> {
    fn read(&mut self, a: u32) -> u8 {
        let (bank, addr) = ((a >> 16) as u8, a as u16);
        // the vectors come from the registers, not from the ROM
        if bank == 0 {
            let vector = match addr & 0xFFFE {
                0xFFEA | 0xFFFA => Some(0x05),
                0xFFEE | 0xFFFE => Some(0x07),
                0xFFFC => Some(0x03),
                _ => None,
            };
            if let Some(v) = vector {
                self.spent += 2;
                return self.io.regs[v + (addr & 1) as usize];
            }
        }
        let mut cost = 2;
        let v = match bank {
            0x00..=0x3F | 0x80..=0xBF => match addr {
                0x0000..=0x07FF => self.io.iram[addr as usize],
                0x2200..=0x23FF => self.io.read_reg(self.mem.rom, addr, 0),
                0x3000..=0x37FF => self.io.iram[addr as usize & (IRAM - 1)],
                0x6000..=0x7FFF => {
                    cost = 4;
                    let m = self.io.regs[0x25];
                    let at = (m as usize & 0x7F) * 0x2000 + (addr as usize & 0x1FFF);
                    if m & 0x80 != 0 {
                        self.io.bitmap_read(self.mem.bw, at)
                    } else {
                        byte_of(self.mem.bw, at & 0x3FFFF)
                    }
                }
                _ => self.io.rom_byte(self.mem.rom, bank, addr).unwrap_or(0),
            },
            0x40..=0x4F => {
                cost = 4;
                byte_of(self.mem.bw, (bank as usize & 0x0F) << 16 | addr as usize)
            }
            0x60..=0x6F => {
                cost = 4;
                let at = (bank as usize & 0x0F) << 16 | addr as usize;
                self.io.bitmap_read(self.mem.bw, at)
            }
            _ => self.io.rom_byte(self.mem.rom, bank, addr).unwrap_or(0),
        };
        self.spent += cost;
        v
    }

    fn write(&mut self, a: u32, v: u8) {
        let (bank, addr) = ((a >> 16) as u8, a as u16);
        let mut cost = 2;
        let enabled = self.io.regs[0x27] & 0x80 != 0;
        let ciwp = self.io.regs[0x2A];
        match bank {
            0x00..=0x3F | 0x80..=0xBF => match addr {
                0x0000..=0x07FF => self.io.iram_write(addr as usize, v, ciwp),
                0x2200..=0x22FF => {
                    // the SA-1 cannot reset itself, so the processor it is handed to is a spare one
                    let mut none = Cpu::new();
                    self.io.write_reg(&mut none, self.mem, addr, v);
                }
                0x3000..=0x37FF => self.io.iram_write(addr as usize & (IRAM - 1), v, ciwp),
                0x6000..=0x7FFF => {
                    cost = 4;
                    let m = self.io.regs[0x25];
                    let at = (m as usize & 0x7F) * 0x2000 + (addr as usize & 0x1FFF);
                    if m & 0x80 != 0 {
                        self.io.bitmap_write(self.mem.bw, at, v);
                    } else {
                        self.io.bw_write(self.mem.bw, at & 0x3FFFF, v, enabled);
                    }
                }
                _ => {}
            },
            0x40..=0x4F => {
                cost = 4;
                let at = (bank as usize & 0x0F) << 16 | addr as usize;
                self.io.bw_write(self.mem.bw, at, v, enabled);
            }
            0x60..=0x6F => {
                cost = 4;
                let at = (bank as usize & 0x0F) << 16 | addr as usize;
                self.io.bitmap_write(self.mem.bw, at, v);
            }
            _ => {}
        }
        self.spent += cost;
    }

    fn idle(&mut self, _a: u32) {
        self.spent += 2;
    }
}

impl Sa1 {
    /// Runs for `clocks` master clocks.
    pub fn run(&mut self, clocks: u64, mem: &mut Mem) {
        self.io.timer(clocks);
        if self.io.regs[0x00] & 0x60 != 0 {
            self.budget = 0;
            return;
        }
        self.budget += clocks as i64;
        while self.budget > 0 {
            let enable = self.io.regs[0x0A];
            let irq = (self.io.cpu_irq && enable & 0x80 != 0)
                || (self.io.timer_irq && enable & 0x40 != 0)
                || (self.io.dma_irq && enable & 0x20 != 0);
            self.cpu.set_irq(irq);
            if self.io.nmi_edge && enable & 0x10 != 0 {
                self.io.nmi_edge = false;
                self.cpu.trigger_nmi();
            }
            if self.cpu.waiting && !irq && !self.cpu.nmi_pending {
                self.budget = 0;
                return;
            }
            let mut bus = Sa1Bus {
                io: &mut self.io,
                mem,
                spent: 0,
            };
            self.cpu.step(&mut bus);
            self.budget -= bus.spent.max(2) as i64;
        }
    }

    /// Whether the fields a saved state sets are in range.
    pub fn check_state(&self) -> Result<(), String> {
        let io = &self.io;
        if io.h >= 512
            || io.v >= 512
            || io.dot_clocks >= 4
            || io.vbit >= 1 << 27
            || io.line2 > 15
            || !(-(1 << 40)..1 << 40).contains(&self.budget)
        {
            return Err("the SA-1 is out of range".to_string());
        }
        Ok(())
    }

    /// The interrupt line to the SNES.
    pub fn irq(&self) -> bool {
        let enable = self.io.regs[0x01];
        (self.io.snes_irq && enable & 0x80 != 0) || (self.io.chdma_irq && enable & 0x20 != 0)
    }

    /// The vector byte the SNES gets from the registers instead of the ROM.
    pub fn snes_vector(&self, addr: u16) -> Option<u8> {
        let scnt = self.io.regs[0x09];
        let at = match addr {
            0xFFEA | 0xFFEB if scnt & 0x10 != 0 => 0x0C,
            0xFFEE | 0xFFEF if scnt & 0x40 != 0 => 0x0E,
            _ => return None,
        };
        Some(self.io.regs[at + (addr & 1) as usize])
    }

    /// A read by the SNES; `None` where the cartridge does not answer.
    pub fn snes_read(&mut self, mem: &mut Mem, bank: u8, addr: u16, open: u8) -> Option<u8> {
        Some(match bank {
            0x00..=0x3F | 0x80..=0xBF => match addr {
                0x2200..=0x23FF => self.io.read_reg(mem.rom, addr, open),
                0x3000..=0x37FF => self.io.iram[addr as usize & (IRAM - 1)],
                0x6000..=0x7FFF => {
                    let at = (self.io.regs[0x24] as usize & 0x1F) * 0x2000;
                    byte_of(mem.bw, at + (addr as usize & 0x1FFF))
                }
                0xFFE0..=0xFFFF => match self.snes_vector(addr) {
                    Some(v) if bank == 0 => v,
                    _ => self.io.rom_byte(mem.rom, bank, addr)?,
                },
                _ => self.io.rom_byte(mem.rom, bank, addr)?,
            },
            0x40..=0x4F => {
                let at = (bank as usize & 0x0F) << 16 | addr as usize;
                if self.io.convert == 1 {
                    self.io.converted(mem.bw, at)
                } else {
                    byte_of(mem.bw, at)
                }
            }
            _ => self.io.rom_byte(mem.rom, bank, addr)?,
        })
    }

    pub fn snes_write(&mut self, mem: &mut Mem, bank: u8, addr: u16, v: u8) {
        let enabled = self.io.regs[0x26] & 0x80 != 0;
        match bank {
            0x00..=0x3F | 0x80..=0xBF => match addr {
                0x2200..=0x22FF => self.io.write_reg(&mut self.cpu, mem, addr, v),
                0x3000..=0x37FF => {
                    let mask = self.io.regs[0x29];
                    self.io.iram_write(addr as usize & (IRAM - 1), v, mask);
                }
                0x6000..=0x7FFF => {
                    let at = (self.io.regs[0x24] as usize & 0x1F) * 0x2000;
                    self.io
                        .bw_write(mem.bw, at + (addr as usize & 0x1FFF), v, enabled);
                }
                _ => {}
            },
            0x40..=0x4F => {
                let at = (bank as usize & 0x0F) << 16 | addr as usize;
                self.io.bw_write(mem.bw, at, v, enabled);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(s: &mut Sa1, mem: &mut Mem, addr: u16, v: u8) {
        s.snes_write(mem, 0, addr, v);
    }

    #[test]
    fn divides_and_accumulates() {
        let mut io = Io::default();
        io.regs[0x50] = 1;
        (io.ma, io.mb) = ((-7i16) as u16, 2);
        io.arithmetic();
        assert_eq!(io.mr, 0x0001_FFFC, "quotient -4, remainder 1");
        io.regs[0x50] = 2;
        io.mr = 0;
        for _ in 0..2 {
            (io.ma, io.mb) = ((-3i16) as u16, 4);
            io.arithmetic();
        }
        assert_eq!(io.mr, 0xFF_FFFF_FFE8);
    }

    #[test]
    fn the_second_processor_starts_at_its_vector_and_interrupts() {
        let mut rom = vec![0u8; 0x8000];
        // LDA #$80; STA $2209; STP
        rom[..6].copy_from_slice(&[0xA9, 0x80, 0x8D, 0x09, 0x22, 0xDB]);
        let mut bw = vec![0u8; 0x2000];
        let mut mem = Mem {
            rom: &rom,
            bw: &mut bw,
        };
        let mut s = Sa1::default();
        write(&mut s, &mut mem, 0x2201, 0x80);
        write(&mut s, &mut mem, 0x2203, 0x00);
        write(&mut s, &mut mem, 0x2204, 0x80);
        s.run(100, &mut mem);
        assert!(!s.irq(), "it is held in reset");
        write(&mut s, &mut mem, 0x2200, 0x00);
        s.run(100, &mut mem);
        assert!(s.irq());
        write(&mut s, &mut mem, 0x2202, 0x80);
        assert!(!s.irq());
    }
}
