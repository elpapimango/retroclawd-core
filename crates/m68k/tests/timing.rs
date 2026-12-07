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

// ---- the instruction cache ----

const NOP: u16 = 0x4E71;
/// `dbf d0,self`
const DBF_SELF: [u16; 2] = [0x51C8, 0xFFFE];
/// `movec d1,cacr`
const MOVEC_D1_CACR: [u16; 2] = [0x4E7B, 0x1002];

/// Runs one instruction at `pc`; the number of priced accesses it made.
fn calls_at(c: &mut Cpu, ram: &mut Ram, pc: u32) -> usize {
    c.pc = pc;
    ram.calls.clear();
    c.step(ram);
    ram.calls.len()
}

fn cached(ram: &mut Ram) -> Cpu {
    ram.put(0x100, &[NOP, NOP, NOP, NOP]);
    ram.put(0x200, &[NOP]);
    ram.put(0x320, &MOVEC_D1_CACR); // cache entry 8, clear of the lines under test
    let mut c = cpu(Model::M68020, 0x100, true);
    c.cacr = 1;
    c
}

#[test]
fn a_cached_loop_costs_no_fetches() {
    let mut ram = Ram::new(3);
    ram.put(0x100, &DBF_SELF);
    let mut c = cpu(Model::M68020, 0x100, true);
    c.cacr = 1;
    c.d[0] = 10;
    assert_eq!(calls_at(&mut c, &mut ram, 0x100), 1);
    assert_eq!(ram.calls[0], (0x100, Size::L, false, 0));
    assert_eq!(calls_at(&mut c, &mut ram, 0x100), 0);
    assert_eq!(calls_at(&mut c, &mut ram, 0x100), 0);
}

#[test]
fn cache_off_fetches_each_longword_once() {
    let mut ram = Ram::new(3);
    ram.put(0x100, &[NOP, NOP, NOP, NOP]);
    let mut c = cpu(Model::M68020, 0x100, true);
    let total: usize = (0..4)
        .map(|i| calls_at(&mut c, &mut ram, 0x100 + 2 * i))
        .sum();
    assert_eq!(total, 2);
}

#[test]
fn cache_off_refetches_a_loop_each_time() {
    let mut ram = Ram::new(3);
    ram.put(0x100, &DBF_SELF);
    let mut c = cpu(Model::M68020, 0x100, true);
    c.d[0] = 10;
    for _ in 0..3 {
        assert_eq!(calls_at(&mut c, &mut ram, 0x100), 1);
    }
}

#[test]
fn freeze_keeps_old_entries_and_fills_none() {
    let mut ram = Ram::new(3);
    let mut c = cached(&mut ram);
    assert_eq!(calls_at(&mut c, &mut ram, 0x100), 1);
    c.cacr = 3;
    assert_eq!(calls_at(&mut c, &mut ram, 0x200), 1);
    assert_eq!(calls_at(&mut c, &mut ram, 0x200), 1);
    assert_eq!(calls_at(&mut c, &mut ram, 0x100), 0);
}

#[test]
fn clear_all_forces_a_miss() {
    let mut ram = Ram::new(3);
    let mut c = cached(&mut ram);
    calls_at(&mut c, &mut ram, 0x100);
    c.d[1] = 9;
    calls_at(&mut c, &mut ram, 0x320);
    assert_eq!(calls_at(&mut c, &mut ram, 0x100), 1);
}

#[test]
fn clear_entry_clears_only_that_entry() {
    let mut ram = Ram::new(3);
    let mut c = cached(&mut ram);
    calls_at(&mut c, &mut ram, 0x100);
    calls_at(&mut c, &mut ram, 0x104);
    c.caar = 0x104;
    c.d[1] = 5;
    calls_at(&mut c, &mut ram, 0x320);
    assert_eq!(calls_at(&mut c, &mut ram, 0x104), 1);
    assert_eq!(calls_at(&mut c, &mut ram, 0x100), 0);
}

#[test]
fn cacr_reads_back_enable_and_freeze_only() {
    let mut ram = Ram::new(3);
    let mut c = cached(&mut ram);
    c.d[1] = 0xF;
    calls_at(&mut c, &mut ram, 0x320);
    assert_eq!(c.cacr, 3);
}

#[test]
fn a_target_in_the_second_word_and_the_top_of_memory() {
    let mut ram = Ram::new(3);
    ram.put(0x00FF_FFFE, &[NOP]);
    let mut c = cpu(Model::M68020, 0, true);
    c.address_mask = 0x00FF_FFFF;
    c.cacr = 1;
    assert_eq!(calls_at(&mut c, &mut ram, 0x00FF_FFFE), 1);
    assert_eq!(ram.calls[0].0, 0x00FF_FFFC);
}

#[test]
fn the_cache_survives_serialization() {
    let mut ram = Ram::new(3);
    let mut c = cached(&mut ram);
    calls_at(&mut c, &mut ram, 0x100);
    let text = serde_json::to_string(&c).unwrap();
    let mut d: Cpu = serde_json::from_str(&text).unwrap();
    assert_eq!(calls_at(&mut d, &mut ram, 0x100), 0);
}
