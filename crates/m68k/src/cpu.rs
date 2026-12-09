//! The register file, memory access, exceptions and the instruction loop.

use serde::{Deserialize, Serialize};

use crate::bus::{Bus, BusFault, FunctionCode, IackResponse, Size};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Model {
    M68000,
    /// The 68000 instruction set on an 8-bit data bus: every word or long access is made of byte cycles.
    M68008,
    M68010,
    M68020,
    M68030,
    /// The 68040: the 68030's integer unit with its own MMU and cache registers and instructions (`Regs040`), the FPU
    /// built in (as a coprocessor) and no PMMU coprocessor instructions.
    M68040,
}

impl Model {
    pub fn at_least_010(self) -> bool {
        self >= Model::M68010
    }
    pub fn at_least_020(self) -> bool {
        self >= Model::M68020
    }
    pub fn at_least_030(self) -> bool {
        self >= Model::M68030
    }
}

pub(crate) const SR_T1: u16 = 0x8000;
pub(crate) const SR_T0: u16 = 0x4000;
pub(crate) const SR_S: u16 = 0x2000;
pub(crate) const SR_M: u16 = 0x1000;
pub(crate) const SR_I: u16 = 0x0700;
pub(crate) const X: u16 = 0x10;
pub(crate) const N: u16 = 0x08;
pub(crate) const Z: u16 = 0x04;
pub(crate) const V: u16 = 0x02;
pub(crate) const C: u16 = 0x01;

/// Why an instruction stopped: an exception to take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Exc {
    /// A vector; the stacked PC is the address of the instruction (`at_insn`) or of the next one.
    Vector {
        vector: u8,
        at_insn: bool,
        format2: bool,
    },
    /// An odd address on a 68000 or 68010.
    Address { addr: u32, write: bool },
    /// An access the address translation refused: restart the instruction after the handler.
    BusError { addr: u32, write: bool, fc: u8 },
    /// `STOP` or a halted state: end the instruction without an exception.
    Stop,
}

/// The 68040's `MOVEC` registers other than CACR: the translation control, the four transparent translation registers, the
/// MMU status register and the user and supervisor root pointers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Regs040 {
    pub tc: u32,
    pub itt0: u32,
    pub itt1: u32,
    pub dtt0: u32,
    pub dtt1: u32,
    pub mmusr: u32,
    pub urp: u32,
    pub srp: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Cpu {
    pub d: [u32; 8],
    /// A0-A6 and the active stack pointer in `a[7]`.
    pub a: [u32; 8],
    pub pc: u32,
    pub(crate) sr: u16,
    pub model: Model,
    /// 68020 timing (see `timing`): off, `step` returns the flat estimate of 4 clocks an access.
    #[serde(default)]
    pub timing: bool,
    #[serde(default)]
    pub(crate) icache: crate::timing::ICache,
    /// The address lines that exist: every access address is ANDed with it (the 68008: 22 lines, `0x3F_FFFF`; the 48-pin
    /// package has 20, `0xF_FFFF`). `0xFFFF_FFFF` for the other models.
    pub address_mask: u32,
    /// The stack pointers not in use.
    pub usp: u32,
    pub isp: u32,
    pub msp: u32,
    pub vbr: u32,
    pub sfc: u8,
    pub dfc: u8,
    pub cacr: u32,
    pub caar: u32,
    /// The 68040's MMU registers (written and read by `MOVEC`; the translation itself is the machine's, see `Bus::translate`).
    #[serde(default)]
    pub regs040: Regs040,
    /// The interrupt priority level on the pins (set by the machine).
    pub ipl: u8,
    nmi_seen: bool,
    pub stopped: bool,
    pub halted: bool,
    #[serde(skip)]
    pub(crate) insn_pc: u32,
    #[serde(skip)]
    #[allow(dead_code)]
    pub(crate) trace_pending: bool,
    #[serde(skip)]
    pub(crate) clocks: u32,
    /// With timing on, for the instruction being run: its opcode, the end of the words fetched, the clocks of its fetches
    /// and of its last data access.
    #[serde(skip)]
    pub(crate) opcode: u16,
    #[serde(skip)]
    pub(crate) fetch_end: u32,
    #[serde(skip)]
    pub(crate) fetch_clocks: u32,
    #[serde(skip)]
    pub(crate) data_clocks: u32,
    #[serde(skip)]
    pub(crate) fault: Option<(u32, bool)>,
    #[serde(skip)]
    /// The data and size of the last write started (the 68040's access fault frame holds them).
    pub(crate) last_write: (u32, u8),
    #[serde(skip)]
    snapshot: Option<Snapshot>,
}

#[derive(Clone, Debug)]
struct Snapshot {
    d: [u32; 8],
    a: [u32; 8],
    sr: u16,
    usp: u32,
    isp: u32,
    msp: u32,
}

impl Cpu {
    pub fn new(model: Model) -> Self {
        Cpu {
            d: [0; 8],
            a: [0; 8],
            pc: 0,
            sr: SR_S | SR_I,
            model,
            timing: false,
            icache: Default::default(),
            address_mask: if model == Model::M68008 {
                0x3F_FFFF
            } else {
                0xFFFF_FFFF
            },
            usp: 0,
            isp: 0,
            msp: 0,
            vbr: 0,
            sfc: 0,
            dfc: 0,
            cacr: 0,
            caar: 0,
            regs040: Regs040::default(),
            ipl: 0,
            nmi_seen: false,
            stopped: false,
            halted: false,
            insn_pc: 0,
            trace_pending: false,
            clocks: 0,
            opcode: 0,
            fetch_end: 0,
            fetch_clocks: 0,
            data_clocks: 0,
            fault: None,
            last_write: (0, 1),
            snapshot: None,
        }
    }

    pub fn sr(&self) -> u16 {
        self.sr
    }

    pub fn ccr(&self) -> u8 {
        (self.sr & 0x1F) as u8
    }

    /// The bits of SR the model has.
    fn sr_mask(&self) -> u16 {
        if self.model.at_least_020() {
            0xF71F
        } else {
            0xA71F
        }
    }

    /// Writes SR, switching the stack pointer when S or M change.
    pub fn set_sr(&mut self, value: u16) {
        let value = value & self.sr_mask();
        let old = self.sr;
        let (os, om) = (old & SR_S != 0, old & SR_M != 0);
        let (ns, nm) = (value & SR_S != 0, value & SR_M != 0);
        // save the active stack pointer
        match (os, om) {
            (false, _) => self.usp = self.a[7],
            (true, true) => self.msp = self.a[7],
            (true, false) => self.isp = self.a[7],
        }
        self.sr = value;
        self.a[7] = match (ns, nm) {
            (false, _) => self.usp,
            (true, true) => self.msp,
            (true, false) => self.isp,
        };
    }

    pub(crate) fn set_ccr(&mut self, value: u16) {
        self.sr = (self.sr & !0x1F) | (value & 0x1F);
    }

    pub(crate) fn flag(&self, f: u16) -> bool {
        self.sr & f != 0
    }

    pub(crate) fn set_flag(&mut self, f: u16, on: bool) {
        if on {
            self.sr |= f;
        } else {
            self.sr &= !f;
        }
    }

    pub fn supervisor(&self) -> bool {
        self.sr & SR_S != 0
    }

    pub(crate) fn data_fc(&self) -> u8 {
        if self.supervisor() { 5 } else { 1 }
    }

    pub(crate) fn prog_fc(&self) -> u8 {
        if self.supervisor() { 6 } else { 2 }
    }

    // ---- memory ----

    fn tr<B: Bus>(&self, bus: &mut B, addr: u32, fc: u8, write: bool) -> Result<u32, Exc> {
        bus.translate(addr, FunctionCode(fc), write)
            .map(|p| p & self.address_mask)
            .map_err(|_| Exc::BusError { addr, write, fc })
    }

    pub(crate) fn read_mem<B: Bus>(
        &mut self,
        bus: &mut B,
        addr: u32,
        size: Size,
        fc: u8,
    ) -> Result<u32, Exc> {
        self.charge(bus, addr, size, false);
        self.read_raw(bus, addr, size, fc)
    }

    /// `read_mem` without its clocks.
    fn read_raw<B: Bus>(&mut self, bus: &mut B, addr: u32, size: Size, fc: u8) -> Result<u32, Exc> {
        if size == Size::Byte {
            let p = self.tr(bus, addr, fc, false)?;
            return Ok(cycle_read(bus, p, size, fc, addr)? & 0xFF);
        }
        if self.model == Model::M68008 {
            // An 8-bit bus: the high byte first, four clocks each (no address error: there is no odd boundary).
            let n = size.bytes();
            let mut v = 0u32;
            for i in 0..n {
                let a = addr.wrapping_add(i);
                let p = self.tr(bus, a, fc, false)?;
                v = v << 8 | cycle_read(bus, p, Size::Byte, fc, a)? & 0xFF;
            }
            self.clocks += 4 * (n - 1);
            return Ok(v);
        }
        if addr & 1 != 0 {
            if !self.model.at_least_020() {
                return Err(Exc::Address { addr, write: false });
            }
            // unaligned on the 68020+: byte by byte
            let n = size.bytes();
            let mut v = 0u32;
            for i in 0..n {
                let a = addr.wrapping_add(i);
                let p = self.tr(bus, a, fc, false)?;
                v = v << 8 | cycle_read(bus, p, Size::Byte, fc, a)? & 0xFF;
            }
            return Ok(v);
        }
        if size == Size::Long && (addr & 2 != 0 || !self.model.at_least_020()) {
            let a2 = addr.wrapping_add(2);
            let (p1, p2) = (self.tr(bus, addr, fc, false)?, self.tr(bus, a2, fc, false)?);
            let hi = cycle_read(bus, p1, Size::Word, fc, addr)? & 0xFFFF;
            let lo = cycle_read(bus, p2, Size::Word, fc, a2)? & 0xFFFF;
            return Ok(hi << 16 | lo);
        }
        let p = self.tr(bus, addr, fc, false)?;
        Ok(cycle_read(bus, p, size, fc, addr)? & size.mask())
    }

    pub(crate) fn write_mem<B: Bus>(
        &mut self,
        bus: &mut B,
        addr: u32,
        size: Size,
        value: u32,
        fc: u8,
    ) -> Result<(), Exc> {
        self.charge(bus, addr, size, true);
        self.last_write = (value, size.bytes() as u8);
        if size == Size::Byte {
            let p = self.tr(bus, addr, fc, true)?;
            cycle_write(bus, p, size, value & 0xFF, fc, addr)?;
            return Ok(());
        }
        if self.model == Model::M68008 {
            let n = size.bytes();
            for i in 0..n {
                let a = addr.wrapping_add(i);
                let p = self.tr(bus, a, fc, true)?;
                cycle_write(
                    bus,
                    p,
                    Size::Byte,
                    (value >> (8 * (n - 1 - i))) & 0xFF,
                    fc,
                    a,
                )?;
            }
            self.clocks += 4 * (n - 1);
            return Ok(());
        }
        if addr & 1 != 0 {
            if !self.model.at_least_020() {
                return Err(Exc::Address { addr, write: true });
            }
            let n = size.bytes();
            for i in 0..n {
                let shift = 8 * (n - 1 - i);
                let a = addr.wrapping_add(i);
                let p = self.tr(bus, a, fc, true)?;
                cycle_write(bus, p, Size::Byte, (value >> shift) & 0xFF, fc, a)?;
            }
            return Ok(());
        }
        if size == Size::Long && (addr & 2 != 0 || !self.model.at_least_020()) {
            let a2 = addr.wrapping_add(2);
            let (p1, p2) = (self.tr(bus, addr, fc, true)?, self.tr(bus, a2, fc, true)?);
            cycle_write(bus, p1, Size::Word, value >> 16, fc, addr)?;
            cycle_write(bus, p2, Size::Word, value & 0xFFFF, fc, a2)?;
            return Ok(());
        }
        let p = self.tr(bus, addr, fc, true)?;
        cycle_write(bus, p, size, value & size.mask(), fc, addr)?;
        Ok(())
    }

    pub(crate) fn rd<B: Bus>(&mut self, bus: &mut B, addr: u32, size: Size) -> Result<u32, Exc> {
        let fc = self.data_fc();
        self.read_mem(bus, addr, size, fc)
    }

    pub(crate) fn wr<B: Bus>(
        &mut self,
        bus: &mut B,
        addr: u32,
        size: Size,
        value: u32,
    ) -> Result<(), Exc> {
        let fc = self.data_fc();
        self.write_mem(bus, addr, size, value, fc)
    }

    /// Fetches the next instruction word and advances the PC.
    pub fn fetch16<B: Bus>(&mut self, bus: &mut B) -> Result<u16, CpuFault> {
        self.fetch_word(bus).map_err(|_| CpuFault)
    }

    pub(crate) fn fetch_word<B: Bus>(&mut self, bus: &mut B) -> Result<u16, Exc> {
        let fc = self.prog_fc();
        let pc = self.pc;
        let v = if self.timed() {
            self.charge_fetch(bus, pc);
            self.read_raw(bus, pc, Size::Word, fc)? as u16
        } else {
            self.read_mem(bus, pc, Size::Word, fc)? as u16
        };
        self.pc = pc.wrapping_add(2);
        if pc == self.insn_pc {
            self.opcode = v;
        }
        self.fetch_end = self.pc;
        Ok(v)
    }

    pub(crate) fn fetch_long<B: Bus>(&mut self, bus: &mut B) -> Result<u32, Exc> {
        let hi = self.fetch_word(bus)? as u32;
        let lo = self.fetch_word(bus)? as u32;
        Ok(hi << 16 | lo)
    }

    pub(crate) fn push_word<B: Bus>(&mut self, bus: &mut B, v: u16) -> Result<(), Exc> {
        self.a[7] = self.a[7].wrapping_sub(2);
        let a = self.a[7];
        self.wr(bus, a, Size::Word, v as u32)
    }

    pub(crate) fn push_long<B: Bus>(&mut self, bus: &mut B, v: u32) -> Result<(), Exc> {
        self.a[7] = self.a[7].wrapping_sub(4);
        let a = self.a[7];
        self.wr(bus, a, Size::Long, v)
    }

    pub(crate) fn pop_word<B: Bus>(&mut self, bus: &mut B) -> Result<u16, Exc> {
        let a = self.a[7];
        let v = self.rd(bus, a, Size::Word)? as u16;
        self.a[7] = a.wrapping_add(2);
        Ok(v)
    }

    pub(crate) fn pop_long<B: Bus>(&mut self, bus: &mut B) -> Result<u32, Exc> {
        let a = self.a[7];
        let v = self.rd(bus, a, Size::Long)?;
        self.a[7] = a.wrapping_add(4);
        Ok(v)
    }

    // ---- exceptions ----

    /// A long from supervisor data space, as two words, for the vectors. A refused read halts (a double bus fault).
    fn supervisor_long<B: Bus>(&mut self, bus: &mut B, addr: u32) -> u32 {
        let mut value = 0;
        for a in [addr, addr.wrapping_add(2)] {
            match bus.read(a, Size::Word, FunctionCode::SUPERVISOR_DATA) {
                Ok(word) => value = value << 16 | word & 0xFFFF,
                Err(BusFault) => self.halted = true,
            }
        }
        value
    }

    /// Reads a vector through the vector base register.
    pub(crate) fn vector_address<B: Bus>(&mut self, bus: &mut B, vector: u8) -> u32 {
        let addr = self.vbr.wrapping_add(vector as u32 * 4);
        self.supervisor_long(bus, addr & !1)
    }

    /// Stacks an exception frame and continues at the vector's handler. `format2`: the 68020/68030 six-word frame
    /// with the address of the instruction (for CHK, TRAPcc, TRAPV, divide by zero and trace).
    pub(crate) fn take_exception<B: Bus>(
        &mut self,
        bus: &mut B,
        vector: u8,
        stacked_pc: u32,
        sr: u16,
        format2: bool,
        instruction_pc: u32,
    ) {
        let r = (|| -> Result<(), Exc> {
            let model = self.model;
            if !model.at_least_010() {
                self.push_long(bus, stacked_pc)?;
                self.push_word(bus, sr)?;
            } else if format2 && model.at_least_020() {
                self.push_long(bus, instruction_pc)?;
                self.push_word(bus, 0x2000 | (vector as u16) << 2)?;
                self.push_long(bus, stacked_pc)?;
                self.push_word(bus, sr)?;
            } else {
                self.push_word(bus, (vector as u16) << 2)?;
                self.push_long(bus, stacked_pc)?;
                self.push_word(bus, sr)?;
            }
            Ok(())
        })();
        if r.is_err() {
            self.halted = true;
            return;
        }
        self.pc = self.vector_address(bus, vector);
    }

    /// Enters supervisor mode with the trace bits cleared (the master bit is left alone); returns the old SR.
    pub(crate) fn enter_supervisor(&mut self) -> u16 {
        let old = self.sr;
        self.set_sr((old | SR_S) & !(SR_T1 | SR_T0));
        old
    }

    pub(crate) fn process(&mut self, bus: &mut impl Bus, e: Exc) {
        self.clocks += 34;
        match e {
            Exc::Stop => {}
            Exc::Vector {
                vector,
                at_insn,
                format2,
            } => {
                let old = self.enter_supervisor();
                let stacked = if at_insn { self.insn_pc } else { self.pc };
                let ipc = self.insn_pc;
                self.take_exception(bus, vector, stacked, old, format2, ipc);
            }
            Exc::BusError { addr, write, fc } => self.bus_error(bus, addr, write, fc),
            Exc::Address { addr, write } => {
                self.fault = Some((addr, write));
                let old = self.enter_supervisor();
                let ipc = self.insn_pc;
                let r = self.push_fault_frame(bus, addr, write, self.data_fc(), old, ipc, 3);
                if r.is_err() {
                    self.halted = true;
                    return;
                }
                self.pc = self.vector_address(bus, 3);
            }
        }
    }

    /// The frame of an address error or a refused access on a model before the 68020: the 68000's group 0 frame (7 words) or the
    /// 68010's format 8 (zeros for the internal state, the fault address and the read/write bit where the manuals put them),
    /// and on the 68020 and later the format A one for an address error. `vector` is the vector number the frame names.
    #[allow(clippy::too_many_arguments)]
    fn push_fault_frame<B: Bus>(
        &mut self,
        bus: &mut B,
        addr: u32,
        write: bool,
        fc: u8,
        old: u16,
        ipc: u32,
        vector: u16,
    ) -> Result<(), Exc> {
        if !self.model.at_least_010() {
            let ir = 0u16;
            self.push_long(bus, ipc)?;
            self.push_word(bus, old)?;
            self.push_word(bus, ir)?;
            self.push_long(bus, addr)?;
            self.push_word(bus, if write { 0 } else { 0x10 } | u16::from(fc))?;
        } else {
            let ssw: u16 = if write { 0 } else { 0x100 } | u16::from(fc);
            let words = if self.model.at_least_020() { 12 } else { 24 };
            for _ in 0..words {
                self.push_word(bus, 0)?;
            }
            self.push_long(bus, addr)?;
            self.push_word(bus, ssw)?;
            self.push_word(bus, 0)?;
            let fmt: u16 = if self.model.at_least_020() {
                0xA000
            } else {
                0x8000
            };
            self.push_word(bus, fmt | vector << 2)?;
            self.push_long(bus, ipc)?;
            self.push_word(bus, old)?;
        }
        Ok(())
    }

    /// An access fault: registers back to the start of the instruction, a format B frame (46 words: the header, the
    /// special status word, the fault address, zeros for the pipeline and internal state) with the PC of the
    /// instruction, and the bus error vector. `RTE` restarts the instruction.
    fn bus_error<B: Bus>(&mut self, bus: &mut B, addr: u32, write: bool, fc: u8) {
        self.fault = Some((addr, write));
        let after = self.sr;
        if let Some(s) = self.snapshot.take() {
            self.d = s.d;
            self.a = s.a;
            self.sr = s.sr;
            self.usp = s.usp;
            self.isp = s.isp;
            self.msp = s.msp;
        }
        let mut old = self.enter_supervisor();
        let mut pc = self.insn_pc;
        if self.model == Model::M68040 {
            // As the reference shows (probe p22): a refused write is posted, so the instruction completes: the flags it set
            // and the address of the next instruction are stacked, and the write sits in write-back buffer 3.
            if write {
                pc = self.pc;
                old = (old & !0x1F) | (after & 0x1F);
            }
            // Format 7: 30 words. The fault address is the faulting address and the effective address field stays zero (the reference's); SSW: ATC fault
            // (bit 10), read (bit 8), the function code in TM (bits 2-0). The write-back words stay zero.
            let ssw: u16 = 0x0400 | if write { 0 } else { 0x0100 } | (fc as u16 & 7);
            let mut w = [0u16; 30];
            w[0] = old;
            w[1] = (pc >> 16) as u16;
            w[2] = pc as u16;
            w[3] = 0x7000 | 2 << 2;
            w[6] = ssw;
            w[10] = (addr >> 16) as u16;
            w[11] = addr as u16;
            w[12] = (addr >> 16) as u16;
            w[13] = addr as u16;
            if write {
                let (v, size) = self.last_write;
                let sz: u16 = match size {
                    1 => 0x20,
                    2 => 0x40,
                    _ => 0,
                };
                w[7] = 0x80 | sz | (fc as u16 & 7);
                w[14] = (v >> 16) as u16;
                w[15] = v as u16;
            }
            let r = (|| -> Result<(), Exc> {
                for i in (0..30).rev() {
                    self.push_word(bus, w[i])?;
                }
                Ok(())
            })();
            if r.is_err() {
                self.halted = true;
                return;
            }
            self.pc = self.vector_address(bus, 2);
            return;
        }
        if !self.model.at_least_020() {
            if self
                .push_fault_frame(bus, addr, write, fc & 7, old, pc, 2)
                .is_err()
            {
                self.halted = true;
                return;
            }
            self.pc = self.vector_address(bus, 2);
            return;
        }
        let ssw: u16 = 0x0100 | if write { 0 } else { 0x40 } | (fc as u16 & 7);
        let mut w = [0u16; 46];
        w[0] = old;
        w[1] = (pc >> 16) as u16;
        w[2] = pc as u16;
        w[3] = 0xB000 | 2 << 2;
        w[5] = ssw;
        w[8] = (addr >> 16) as u16;
        w[9] = addr as u16;
        let r = (|| -> Result<(), Exc> {
            for i in (0..46).rev() {
                self.push_word(bus, w[i])?;
            }
            Ok(())
        })();
        if r.is_err() {
            self.halted = true;
            return;
        }
        self.pc = self.vector_address(bus, 2);
    }

    /// RESET: the stack pointer and the program counter from the vector table.
    pub fn reset<B: Bus>(&mut self, bus: &mut B) {
        self.sr = SR_S | SR_I;
        self.vbr = 0;
        self.sfc = 0;
        self.dfc = 0;
        self.cacr = 0;
        self.icache = Default::default();
        self.stopped = false;
        self.halted = false;
        self.isp = self.supervisor_long(bus, 0);
        self.a[7] = self.isp;
        self.pc = self.supervisor_long(bus, 4);
    }

    /// Runs one instruction (or takes one interrupt) and returns an estimate of the clocks it took.
    pub fn step<B: Bus>(&mut self, bus: &mut B) -> u32 {
        self.clocks = 0;
        self.fetch_clocks = 0;
        self.data_clocks = 0;
        if self.halted {
            return 4;
        }
        // interrupts
        let level = self.ipl;
        let mask = ((self.sr & SR_I) >> 8) as u8;
        let edge = level == 7 && !self.nmi_seen;
        if level != 7 {
            self.nmi_seen = false;
        }
        if level > mask || edge {
            if level == 7 {
                self.nmi_seen = true;
            }
            self.stopped = false;
            self.interrupt(bus, level);
            return self.clocks.max(44);
        }
        if self.stopped {
            return 4;
        }
        self.insn_pc = self.pc;
        // the 68030's PMMU can refuse an access half way through an instruction: remember the registers
        self.snapshot = if self.model.at_least_030() {
            Some(Snapshot {
                d: self.d,
                a: self.a,
                sr: self.sr,
                usp: self.usp,
                isp: self.isp,
                msp: self.msp,
            })
        } else {
            None
        };
        let trace = self.sr & SR_T1 != 0;
        let result = self.execute(bus);
        match result {
            Ok(()) => {
                if self.timed() {
                    self.finish_timing(bus);
                }
                if trace && !self.stopped {
                    self.trace_exception(bus);
                }
            }
            Err(Exc::Stop) => {}
            Err(e) => self.process(bus, e),
        }
        // with timing on, an instruction hidden under an earlier access costs nothing
        if self.timed() {
            self.clocks
        } else {
            self.clocks.max(4)
        }
    }

    fn trace_exception<B: Bus>(&mut self, bus: &mut B) {
        let old = self.enter_supervisor();
        let pc = self.pc;
        let ipc = self.insn_pc;
        self.take_exception(bus, 9, pc, old, true, ipc);
    }

    fn interrupt<B: Bus>(&mut self, bus: &mut B, level: u8) {
        let old = self.sr;
        let was_master = old & SR_M != 0;
        self.set_sr((old | SR_S) & !(SR_T1 | SR_T0));
        self.set_sr((self.sr & !SR_I) | (level as u16) << 8);
        let vector = match bus.iack(level) {
            IackResponse::Vector(v) => v,
            IackResponse::Autovector => 24 + level,
            IackResponse::Spurious => 24,
        };
        let pc = self.pc;
        self.take_exception(bus, vector, pc, old, false, pc);
        if self.model.at_least_020() && was_master {
            // the master bit is cleared and a throwaway frame goes on the interrupt stack
            self.set_sr(self.sr & !SR_M);
            let r = (|| -> Result<(), Exc> {
                let sr = self.sr;
                self.push_word(bus, 0x1000 | (vector as u16) << 2)?;
                self.push_long(bus, pc)?;
                self.push_word(bus, sr)
            })();
            if r.is_err() {
                self.halted = true;
            }
        }
    }
}

/// One read cycle at the physical address `p`; a refused one is a bus error at the logical address `addr`.
#[inline]
fn cycle_read<B: Bus>(bus: &mut B, p: u32, size: Size, fc: u8, addr: u32) -> Result<u32, Exc> {
    bus.read(p, size, FunctionCode(fc))
        .map_err(|BusFault| Exc::BusError {
            addr,
            write: false,
            fc,
        })
}

#[inline]
fn cycle_write<B: Bus>(
    bus: &mut B,
    p: u32,
    size: Size,
    value: u32,
    fc: u8,
    addr: u32,
) -> Result<(), Exc> {
    bus.write(p, size, value, FunctionCode(fc))
        .map_err(|BusFault| Exc::BusError {
            addr,
            write: true,
            fc,
        })
}

/// An access fault while a coprocessor fetched an extension word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CpuFault;
