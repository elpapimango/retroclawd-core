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
    fn read(
        &mut self,
        addr: u32,
        size: Size,
        _fc: m68k::FunctionCode,
    ) -> Result<u32, m68k::BusFault> {
        Ok({
            let n = match size {
                Size::Byte => 1,
                Size::Word => 2,
                Size::Long => 4,
            };
            (0..n).fold(0u32, |v, i| {
                v << 8 | u32::from(self.bytes[(addr.wrapping_add(i) & 0xFFFF) as usize])
            })
        })
    }

    fn write(
        &mut self,
        addr: u32,
        size: Size,
        value: u32,
        _fc: m68k::FunctionCode,
    ) -> Result<(), m68k::BusFault> {
        let n = match size {
            Size::Byte => 1,
            Size::Word => 2,
            Size::Long => 4,
        };
        for i in 0..n {
            self.bytes[(addr.wrapping_add(i) & 0xFFFF) as usize] =
                (value >> (8 * (n - 1 - i))) as u8;
        }
        Ok(())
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
    assert_eq!(ram.calls[1], (0x4000, Size::Long, false, 3));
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
    assert_eq!(ram.calls[0], (0x100, Size::Long, false, 0));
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
        // the loop's own longword again, then the refill's three
        assert_eq!(calls_at(&mut c, &mut ram, 0x100), 4);
        assert_eq!(ram.calls[0].0, 0x100);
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

// ---- execution costs ----

/// The clocks of one instruction with a bus that costs nothing: its execution alone.
fn execution(words: &[u16], d0: u32) -> u32 {
    let mut ram = Ram::new(0);
    ram.put(0x100, words);
    let mut c = cpu(Model::M68020, 0x100, true);
    c.cacr = 1;
    c.d[0] = d0;
    c.d[1] = 3;
    c.d[2] = 100_000;
    c.step(&mut ram)
}

#[test]
fn execution_costs_follow_the_reference() {
    assert_eq!(execution(&DBF_SELF, 10), 4, "dbf taken");
    assert_eq!(execution(&DBF_SELF, 0), 6, "dbf expired");
    assert_eq!(execution(&[0xD481], 0), 2, "add.l d1,d2");
    assert_eq!(execution(&[0xC4C1], 0), 22, "mulu.w d1,d2");
    assert_eq!(execution(&[0x84C1], 0), 36, "divu.w d1,d2");
    assert_eq!(execution(&[0xE189], 0), 2, "lsl.l #8,d1");
    assert_eq!(execution(&[0x6002], 0), 2, "bra.s");
    assert_eq!(execution(&[0x4A83], 0), 2, "tst.l d3");
    assert_eq!(execution(&[0x2200], 0), 2, "move.l d0,d1");
    assert_eq!(execution(&[0xE9D0, 0x1008], 0), 6, "bfextu (a0){{0:8}},d1");
    assert_eq!(execution(&[0x4C01, 0x2800], 0), 4, "muls.l d1,d2");
    assert_eq!(execution(&[0x4C41, 0x2802], 0), 4, "divs.l d1,d2");
    // plain moves to and from memory cost their accesses only: nothing with a bus that costs nothing
    assert_eq!(execution(&[MOVE_L_A0_D1], 0), 0, "move.l (a0),d1");
    assert_eq!(execution(&[0x48D0, 0x00FC], 0), 0, "movem.l d2-d7,(a0)");
}

#[test]
fn a_fetch_hides_execution() {
    let mut ram = Ram::new(3);
    ram.put(0x100, &[0xD481, 0xD481]);
    let mut c = cpu(Model::M68020, 0x100, true);
    assert_eq!(c.step(&mut ram), 3, "the fetch is longer than the add");
    assert_eq!(c.step(&mut ram), 2, "the second add came with it");
}

#[test]
fn a_data_access_hides_part_of_the_next_instruction() {
    let mut ram = Ram::new(3);
    ram.put(0x100, &[MOVE_L_A0_D1, 0x51C8, 0xFFFC]);
    let mut c = cpu(Model::M68020, 0x100, true);
    c.cacr = 1;
    c.d[0] = 10;
    c.step(&mut ram);
    c.step(&mut ram);
    // the second time round, everything cached: the read, then dbf's 4 less half the read
    assert_eq!(c.step(&mut ram), 3);
    assert_eq!(c.step(&mut ram), 3);
}

#[test]
fn a_long_data_access_hides_the_work_of_the_next_instructions() {
    // move.l (a0),d1 ; add.l d1,d2 ; dbf d0,back
    let run = |cost| {
        let mut ram = Ram::new(cost);
        ram.put(0x100, &[MOVE_L_A0_D1, 0xD481, 0x51C8, 0xFFFA]);
        let mut c = cpu(Model::M68020, 0x100, true);
        c.cacr = 1;
        c.d[0] = 10;
        for _ in 0..3 {
            c.step(&mut ram);
        }
        [c.step(&mut ram), c.step(&mut ram), c.step(&mut ram)]
    };
    // half the access, at most 4 clocks, shared by what follows; a step can cost nothing
    assert_eq!(run(8), [8, 0, 2]);
    assert_eq!(run(30), [30, 0, 2]);
    assert_eq!(run(3), [3, 1, 4]);
}

#[test]
fn a_bit_field_runs_alongside_its_own_read() {
    // bfextu (a0){0:8},d1 : 6 clocks of work, 5 of them under a 5 clock read
    let run = |cost| {
        let mut ram = Ram::new(cost);
        ram.put(0x100, &[0xE9D0, 0x1008, 0x60FA]);
        let mut c = cpu(Model::M68020, 0x100, true);
        c.cacr = 1;
        c.step(&mut ram);
        c.step(&mut ram);
        c.step(&mut ram)
    };
    assert_eq!(run(3), 6, "the work is longer than the read");
    assert_eq!(run(8), 8, "the read is longer than the work");
}

#[test]
fn a_taken_branch_refills_when_the_cache_is_off() {
    let mut ram = Ram::new(3);
    ram.put(0x100, &[0x60FE]); // bra.s self
    let mut c = cpu(Model::M68020, 0x100, true);
    assert_eq!(c.step(&mut ram), 12);
    assert_eq!(ram.calls.len(), 4);
}
