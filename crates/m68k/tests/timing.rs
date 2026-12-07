//! The opt-in 68020 timing: the instruction cache, the execution costs and `Bus::access_clocks`.

use m68k::{Bus, Cpu, Model, Size};

/// Flat RAM of 64 KiB (addresses wrap) that records every priced access and charges `cost` clocks for it.
struct Ram {
    bytes: Vec<u8>,
    cost: u32,
    calls: Vec<(u32, Size, bool, u32)>,
}

impl Ram {
    fn new(cost: u32) -> Self {
        Ram {
            bytes: vec![0; 0x1_0000],
            cost,
            calls: Vec::new(),
        }
    }

    fn put(&mut self, addr: u32, words: &[u16]) {
        for (i, w) in words.iter().enumerate() {
            let a = (addr as usize + 2 * i) & 0xFFFF;
            self.bytes[a] = (w >> 8) as u8;
            self.bytes[a + 1] = *w as u8;
        }
    }
}

impl Bus for Ram {
    fn read(&mut self, addr: u32, size: Size, _fc: u8) -> u32 {
        let n = match size {
            Size::B => 1,
            Size::W => 2,
            Size::L => 4,
        };
        (0..n).fold(0u32, |v, i| {
            v << 8 | u32::from(self.bytes[(addr.wrapping_add(i) & 0xFFFF) as usize])
        })
    }

    fn write(&mut self, addr: u32, size: Size, value: u32, _fc: u8) {
        let n = match size {
            Size::B => 1,
            Size::W => 2,
            Size::L => 4,
        };
        for i in 0..n {
            self.bytes[(addr.wrapping_add(i) & 0xFFFF) as usize] =
                (value >> (8 * (n - 1 - i))) as u8;
        }
    }

    fn access_clocks(&mut self, addr: u32, size: Size, write: bool, elapsed: u32) -> u32 {
        self.calls.push((addr, size, write, elapsed));
        self.cost
    }
}

fn cpu(model: Model, pc: u32, timing: bool) -> Cpu {
    let mut c = Cpu::new(model);
    c.pc = pc;
    c.a[7] = 0x8000;
    c.a[0] = 0x4000;
    c.timing = timing;
    c
}

const MOVE_L_A0_D1: u16 = 0x2210;

#[test]
fn timing_off_returns_the_old_clocks() {
    let mut ram = Ram::new(3);
    ram.put(0x100, &[MOVE_L_A0_D1]);
    let mut c = cpu(Model::M68020, 0x100, false);
    assert_eq!(c.step(&mut ram), 8);
    assert!(ram.calls.is_empty());
}

#[test]
fn timing_on_charges_the_bus() {
    let mut ram = Ram::new(3);
    ram.put(0x100, &[MOVE_L_A0_D1]);
    let mut c = cpu(Model::M68020, 0x100, true);
    assert_eq!(c.step(&mut ram), 6);
    assert_eq!(ram.calls.len(), 2);
    assert_eq!(ram.calls[1], (0x4000, Size::L, false, 3));
}

#[test]
fn other_models_ignore_the_switch() {
    let run = |timing| {
        let mut ram = Ram::new(3);
        ram.put(0x100, &[MOVE_L_A0_D1]);
        let mut c = cpu(Model::M68000, 0x100, timing);
        (c.step(&mut ram), ram.calls.len())
    };
    assert_eq!(run(true), run(false));
}
