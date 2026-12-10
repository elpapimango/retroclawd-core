//! One CPU type for a machine that picks its processor by model.
//!
//! The 68000 has an engine that follows every bus cycle ([`m68000::Cpu`]); the 68010 to 68040 have an instruction-exact one
//! ([`Cpu`]). A machine whose model is a setting (the Amiga 500 and 1200, the Sharp X68000 with its 68000 or 68030) holds a
//! `Processor` and runs it through the same methods whichever it is. The variants are public: a machine that needs an
//! engine's own settings (the family engine's address mask or timing level) builds the variant itself.
//!
//! The serialised form is the externally tagged enum, `{"M68000": ...}` or `{"M68k": ...}`, as the Amiga's own enum had it.

use crate::{Bus, Cpu, Model, m68000};
use serde::{Deserialize, Serialize};

/// A 68k processor of either engine.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Processor {
    /// The bus-cycle-exact 68000.
    M68000(m68000::Cpu),
    /// The instruction-exact family engine.
    M68k(Box<Cpu>),
}

impl Processor {
    /// The exact engine for the 68000, the family engine for every other model (the exact one has a 16-bit bus, so the 68008
    /// is not its).
    pub fn new(model: Model) -> Self {
        match model {
            Model::M68000 => Processor::M68000(m68000::Cpu::new()),
            _ => Processor::M68k(Box::new(Cpu::new(model))),
        }
    }

    /// Both variants are the same engine.
    pub fn same_kind(&self, other: &Processor) -> bool {
        matches!(
            (self, other),
            (Processor::M68000(_), Processor::M68000(_)) | (Processor::M68k(_), Processor::M68k(_))
        )
    }

    /// The reset exception: the stack pointer and program counter from the vector table.
    pub fn reset<B: Bus>(&mut self, bus: &mut B) {
        match self {
            Processor::M68000(c) => {
                c.reset(bus);
            }
            Processor::M68k(c) => c.reset(bus),
        }
    }

    /// The interrupt priority level on the pins, sampled at the next instruction boundary.
    pub fn set_ipl(&mut self, level: u8) {
        match self {
            Processor::M68000(c) => c.set_ipl(level),
            Processor::M68k(c) => c.ipl = level,
        }
    }

    /// Runs one instruction; the clocks it took in the engine's own clocks.
    pub fn step<B: Bus>(&mut self, bus: &mut B) -> u32 {
        match self {
            Processor::M68000(c) => c.step(bus),
            Processor::M68k(c) => c.step(bus),
        }
    }

    pub fn pc(&self) -> u32 {
        match self {
            Processor::M68000(c) => c.pc,
            Processor::M68k(c) => c.pc,
        }
    }

    pub fn set_pc(&mut self, pc: u32) {
        match self {
            Processor::M68000(c) => c.pc = pc,
            Processor::M68k(c) => c.pc = pc,
        }
    }

    pub fn sr(&self) -> u16 {
        match self {
            Processor::M68000(c) => c.sr(),
            Processor::M68k(c) => c.sr(),
        }
    }

    /// D0-D7 and A0-A7, A7 being the stack pointer in use.
    pub fn registers(&self) -> ([u32; 8], [u32; 8]) {
        match self {
            Processor::M68000(c) => {
                let mut a = [0u32; 8];
                a[..7].copy_from_slice(&c.a);
                a[7] = c.a7();
                (c.d, a)
            }
            Processor::M68k(c) => (c.d, c.a),
        }
    }
}
