//! The 68040 MMU against hand-built page tables. Layout used: root table $1000, pointer table $1200, page table $1400
//! (4 KiB pages: 64 entries; 8 KiB pages: 32). Descriptor bits (the user's manual, recalled; `[H?]` until a probe on the
//! reference pins them): table descriptors UDT 1:0, W 2, U 3, address 31:9; page descriptors PDT 1:0, W 2, U 3, M 4,
//! CM 6:5, S 7, G 10, address 31:12 (4 KiB) or 31:13 (8 KiB).

use m68k::{Bus, BusFault, Cpu, Model, Regs040, Size};
use mmu040::{HasMmu040, Mmu040};

struct Sys {
    ram: Vec<u8>,
    mmu: Mmu040,
}

impl Sys {
    fn new() -> Sys {
        Sys {
            ram: vec![0; 0x20000],
            mmu: Mmu040::new(),
        }
    }
    fn put(&mut self, a: usize, v: u32) {
        self.ram[a..a + 4].copy_from_slice(&v.to_be_bytes());
    }
    fn get(&self, a: usize) -> u32 {
        u32::from_be_bytes([
            self.ram[a],
            self.ram[a + 1],
            self.ram[a + 2],
            self.ram[a + 3],
        ])
    }
    /// Root -> pointer -> page table for logical $0000_0000.., the page table entry `page` set to `desc`.
    fn tables(&mut self, page: usize, desc: u32) {
        self.put(0x1000, 0x1200 | 3);
        self.put(0x1200, 0x1400 | 3);
        self.put(0x1400 + 4 * page, desc);
    }
    fn enable(&mut self, tc: u32) {
        let regs = Regs040 {
            tc,
            urp: 0x1000,
            srp: 0x1000,
            ..Regs040::default()
        };
        self.mmu.set_regs(&regs);
    }
}

impl HasMmu040 for Sys {
    fn mmu040(&mut self) -> &mut Mmu040 {
        &mut self.mmu
    }
}

impl Bus for Sys {
    fn read(&mut self, a: u32, s: Size, _fc: m68k::FunctionCode) -> Result<u32, m68k::BusFault> {
        Ok({ (0..s.bytes() as usize).fold(0u32, |v, i| v << 8 | self.ram[a as usize + i] as u32) })
    }
    fn write(
        &mut self,
        a: u32,
        s: Size,
        v: u32,
        _fc: m68k::FunctionCode,
    ) -> Result<(), m68k::BusFault> {
        let n = s.bytes() as usize;
        for i in 0..n {
            self.ram[a as usize + i] = (v >> (8 * (n - 1 - i))) as u8;
        }
        Ok(())
    }
    fn translate(
        &mut self,
        addr: u32,
        fc: m68k::FunctionCode,
        write: bool,
    ) -> Result<u32, BusFault> {
        mmu040::translate(self, addr, fc, write)
    }
}

const E: u32 = 0x8000;
const P8K: u32 = 0x4000;
const USER_DATA: m68k::FunctionCode = m68k::FunctionCode::USER_DATA;
const SUP_DATA: m68k::FunctionCode = m68k::FunctionCode::SUPERVISOR_DATA;

#[test]
fn disabled_is_the_identity() {
    let mut s = Sys::new();
    assert_eq!(s.translate(0x1234_5678, SUP_DATA, false), Ok(0x1234_5678));
}

#[test]
fn a_4k_page_is_found_through_three_levels() {
    let mut s = Sys::new();
    s.tables(3, 0x7000 | 1); // logical page 3 ($3000) -> physical $7000
    s.enable(E);
    assert_eq!(s.translate(0x3123, SUP_DATA, false), Ok(0x7123));
    // the used bits were set in the table descriptors and the page descriptor
    assert_eq!(s.get(0x1000) & 8, 8);
    assert_eq!(s.get(0x1200) & 8, 8);
    assert_eq!(s.get(0x1400 + 12) & 8, 8);
    assert_eq!(s.get(0x1400 + 12) & 0x10, 0, "a read does not set M");
}

#[test]
fn a_write_sets_the_modified_bit_once_the_page_is_known() {
    let mut s = Sys::new();
    s.tables(3, 0x7000 | 1);
    s.enable(E);
    assert_eq!(s.translate(0x3000, SUP_DATA, false), Ok(0x7000)); // now in the ATC without M
    assert_eq!(s.translate(0x3004, SUP_DATA, true), Ok(0x7004));
    assert_eq!(s.get(0x1400 + 12) & 0x10, 0x10);
}

#[test]
fn invalid_supervisor_only_and_write_protected_pages_fault() {
    let mut s = Sys::new();
    s.tables(3, 0); // invalid
    s.enable(E);
    assert_eq!(s.translate(0x3000, SUP_DATA, false), Err(BusFault));
    s.mmu.flush_all();
    s.put(0x1400 + 12, 0x7000 | 1 | 0x80); // supervisor only
    assert_eq!(s.translate(0x3000, USER_DATA, false), Err(BusFault));
    assert_eq!(s.translate(0x3000, SUP_DATA, false), Ok(0x7000));
    s.mmu.flush_all();
    s.put(0x1400 + 12, 0x7000 | 1 | 4); // write protected
    assert_eq!(s.translate(0x3000, USER_DATA, true), Err(BusFault));
    assert_eq!(s.translate(0x3000, USER_DATA, false), Ok(0x7000));
}

#[test]
fn the_user_and_supervisor_root_pointers_are_chosen_by_the_function_code() {
    let mut s = Sys::new();
    s.tables(3, 0x7000 | 1);
    // a second tree for supervisor accesses at $2000/$2200/$2400
    s.put(0x2000, 0x2200 | 3);
    s.put(0x2200, 0x2400 | 3);
    s.put(0x2400 + 12, 0x9000 | 1);
    s.mmu.set_regs(&Regs040 {
        tc: E,
        urp: 0x1000,
        srp: 0x2000,
        ..Regs040::default()
    });
    assert_eq!(s.translate(0x3000, USER_DATA, false), Ok(0x7000));
    assert_eq!(s.translate(0x3000, SUP_DATA, false), Ok(0x9000));
}

#[test]
fn an_8k_page_uses_five_bits_of_page_index() {
    let mut s = Sys::new();
    // 8 KiB pages: 32 entries; logical $6000 is page 3 (3 << 13 = $6000)
    s.tables(3, 0xA000 | 1);
    s.enable(E | P8K);
    assert_eq!(s.translate(0x6FFF, SUP_DATA, false), Ok(0xAFFF));
    assert_eq!(
        s.translate(0x7FFF, SUP_DATA, false),
        Ok(0xBFFF),
        "the 13-bit offset"
    );
}

#[test]
fn transparent_translation_bypasses_the_tables() {
    let mut s = Sys::new();
    s.tables(0, 0); // everything invalid
    s.enable(E);
    // DTT0: base $80, mask $00, enabled, both modes (S field 1x)
    let regs = Regs040 {
        tc: E,
        urp: 0x1000,
        srp: 0x1000,
        dtt0: 0x8000_0000 | 0x8000 | 0x4000,
        ..Regs040::default()
    };
    s.mmu.set_regs(&regs);
    assert_eq!(s.translate(0x80AB_CDEF, SUP_DATA, false), Ok(0x80AB_CDEF));
    assert_eq!(s.translate(0x7000_0000, SUP_DATA, false), Err(BusFault));
    // the mask ignores address bits: $FF in the mask matches any address
    let regs = Regs040 {
        tc: E,
        dtt0: 0x0000_8000 | 0x00FF_0000 | 0x4000,
        ..Regs040::default()
    };
    s.mmu.set_regs(&regs);
    assert_eq!(s.translate(0x1234_5678, SUP_DATA, false), Ok(0x1234_5678));
}

#[test]
fn the_atc_keeps_a_translation_until_it_is_flushed() {
    let mut s = Sys::new();
    s.tables(3, 0x7000 | 1);
    s.enable(E);
    assert_eq!(s.translate(0x3000, SUP_DATA, false), Ok(0x7000));
    s.put(0x1400 + 12, 0x8000 | 1);
    assert_eq!(
        s.translate(0x3000, SUP_DATA, false),
        Ok(0x7000),
        "stale until flushed"
    );
    // PFLUSH (A0) with DFC = supervisor data
    let mut cpu = Cpu::new(Model::M68040);
    cpu.a[0] = 0x3000;
    cpu.dfc = SUP_DATA.0;
    mmu040::execute(&mut cpu, &mut s, 0xF508);
    assert_eq!(s.translate(0x3000, SUP_DATA, false), Ok(0x8000));
}

#[test]
fn ptest_reports_the_page_in_mmusr() {
    let mut s = Sys::new();
    s.tables(3, 0x7000 | 1 | 0x80 | 0x20); // supervisor only, cache mode 01
    s.enable(E);
    let mut cpu = Cpu::new(Model::M68040);
    cpu.a[0] = 0x3456;
    cpu.dfc = SUP_DATA.0;
    mmu040::execute(&mut cpu, &mut s, 0xF568); // PTESTR (A0)
    let m = cpu.regs040.mmusr;
    assert_eq!(m & 0xFFFF_F000, 0x7000, "physical page");
    assert_eq!(m & 1, 1, "resident");
    assert_eq!(m & 0x80, 0x80, "supervisor only");
    assert_eq!(m & 0x60, 0x20, "cache mode");
    assert_eq!(m & 0x800, 0, "no bus error");
    // an invalid page: not resident
    s.put(0x1400 + 12, 0);
    s.mmu.flush_all();
    mmu040::execute(&mut cpu, &mut s, 0xF568);
    assert_eq!(cpu.regs040.mmusr & 1, 0);
}
