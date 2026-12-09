//! The 68040 integer unit. What the reference (PUAE's 68040 model, probe p21 of the Amiga family) shows: every 68030 integer
//! instruction still runs (CHK2, CMP2, CAS2, the 64-bit multiply and divide, PACK, UNPK, MOVEP, the bit fields); CALLM and
//! RTM are illegal; CAAR does not exist; the MOVEC registers TC, ITT0/1, DTT0/1, URP, SRP and MMUSR do, PCR and BUSCR (the
//! 68060's) do not; MOVE16, CINV, CPUSH, PFLUSH and PTEST are line F instructions of the core itself.

use m68k::{Bus, Cpu, Model, Size};

struct Ram(Vec<u8>);

impl Bus for Ram {
    fn read(
        &mut self,
        addr: u32,
        size: Size,
        _fc: m68k::FunctionCode,
    ) -> Result<u32, m68k::BusFault> {
        Ok({
            let a = addr as usize % self.0.len();
            (0..size.bytes() as usize)
                .fold(0u32, |v, i| v << 8 | self.0[(a + i) % self.0.len()] as u32)
        })
    }
    fn write(
        &mut self,
        addr: u32,
        size: Size,
        value: u32,
        _fc: m68k::FunctionCode,
    ) -> Result<(), m68k::BusFault> {
        let n = size.bytes() as usize;
        let len = self.0.len();
        for i in 0..n {
            self.0[(addr as usize + i) % len] = (value >> (8 * (n - 1 - i))) as u8;
        }
        Ok(())
    }
}

/// `words` at $1000, the stack at $8000, vector n at $2000 + 16 n.
fn machine(words: &[u16]) -> (Cpu, Ram) {
    let mut ram = Ram(vec![0; 0x10000]);
    for (i, w) in words.iter().enumerate() {
        ram.0[0x1000 + 2 * i] = (w >> 8) as u8;
        ram.0[0x1001 + 2 * i] = *w as u8;
    }
    for v in 0..64usize {
        let h = 0x2000 + 16 * v as u32;
        ram.0[v * 4..v * 4 + 4].copy_from_slice(&h.to_be_bytes());
    }
    let mut cpu = Cpu::new(Model::M68040);
    cpu.a[7] = 0x8000;
    cpu.isp = 0x8000;
    cpu.pc = 0x1000;
    (cpu, ram)
}

fn run(cpu: &mut Cpu, ram: &mut Ram, n: usize) {
    for _ in 0..n {
        cpu.step(ram);
    }
}

/// The vector the CPU took running `words`, or None when it ran them through.
fn vector_of(words: &[u16]) -> Option<u32> {
    let (mut cpu, mut ram) = machine(words);
    run(&mut cpu, &mut ram, 1);
    (0x2000..0x2400)
        .contains(&cpu.pc)
        .then(|| (cpu.pc - 0x2000) / 16)
}

#[test]
fn the_model_is_a_020_and_up() {
    assert!(
        Model::M68030 < Model::M68040
            && Model::M68040.at_least_020()
            && Model::M68040.at_least_030()
    );
}

#[test]
fn the_030_integer_instructions_the_040_keeps() {
    for (name, w) in [
        ("cmp2.b (a0),d0", vec![0x00D0, 0x0000]),
        ("cas.l d0,d1,(a0)", vec![0x0ED0, 0x0040]),
        ("muls.l d1,d3:d2", vec![0x4C01, 0x2C03]),
        ("divu.l d1,d3:d2", vec![0x4C41, 0x2403]),
        ("pack d0,d1,#0", vec![0x8340, 0x0000]),
        ("unpk d0,d1,#0", vec![0x8380, 0x0000]),
        ("movep.w d0,0(a0)", vec![0x0188, 0x0000]),
        ("bfextu d0{0:8},d1", vec![0xE9C0, 0x1008]),
        ("extb.l d0", vec![0x49C0]),
    ] {
        let (mut cpu, mut ram) = machine(&w);
        cpu.a[0] = 0x4000;
        cpu.d[1] = 3;
        cpu.d[2] = 100;
        run(&mut cpu, &mut ram, 1);
        assert!(
            (0x1000..0x1010).contains(&cpu.pc),
            "{name} left the program: pc {:#x}",
            cpu.pc
        );
    }
}

#[test]
fn callm_rtm_and_the_030_mmu_instructions_are_not_the_040s() {
    assert_eq!(vector_of(&[0x06C0]), Some(4), "rtm d0");
    assert_eq!(vector_of(&[0x06D0, 0x0000]), Some(4), "callm #0,(a0)");
    assert_eq!(
        vector_of(&[0xF010, 0x4000]),
        Some(11),
        "pmove (the 68030 PMMU)"
    );
    assert_eq!(
        vector_of(&[0xF000, 0x2400]),
        Some(11),
        "pflusha (the 68030 PMMU)"
    );
}

#[test]
fn the_040_control_registers() {
    // MOVEC D0,Rc ; MOVEC Rc,D1 for each register the 040 has
    for code in [
        0x003u16, 0x004, 0x005, 0x006, 0x007, 0x805, 0x806, 0x807, 0x801, 0x000, 0x001,
    ] {
        let (mut cpu, mut ram) = machine(&[0x4E7B, code, 0x4E7A, 0x1000 | code]);
        cpu.d[0] = 0xFFFF_FFFF;
        run(&mut cpu, &mut ram, 2);
        assert!(
            (0x1008..0x100A).contains(&cpu.pc),
            "MOVEC {code:#x} trapped"
        );
    }
    // the 68060's PCR and BUSCR and the 68020/030's CAAR are not there
    for code in [0x808u16, 0x008, 0x802] {
        assert_eq!(vector_of(&[0x4E7B, code]), Some(4), "MOVEC D0,{code:#x}");
    }
}

#[test]
fn movec_values_come_back_as_written_with_the_040_masks() {
    // CACR keeps bit 31 (data cache enable) and bit 15 (instruction cache enable); TC bits 15 and 14
    let (mut cpu, mut ram) = machine(&[
        0x4E7B, 0x0002, 0x4E7A, 0x1002, 0x4E7B, 0x0003, 0x4E7A, 0x2003,
    ]);
    cpu.d[0] = 0xFFFF_FFFF;
    run(&mut cpu, &mut ram, 2);
    assert_eq!(cpu.d[1], 0x8000_8000);
    cpu.d[0] = 0xFFFF_FFFF;
    run(&mut cpu, &mut ram, 2);
    assert_eq!(cpu.d[2], 0x0000_C000);
}

#[test]
fn move16_copies_a_line_and_post_increments() {
    // MOVE16 (A0)+,(A1)+ with unaligned pointers: the low four bits of each address are ignored
    let (mut cpu, mut ram) = machine(&[0xF620, 0x9000]);
    for i in 0..16 {
        ram.0[0x4000 + i] = i as u8 + 1;
    }
    cpu.a[0] = 0x4005;
    cpu.a[1] = 0x5003;
    run(&mut cpu, &mut ram, 1);
    assert_eq!(&ram.0[0x5000..0x5010], &(1..=16).collect::<Vec<u8>>()[..]);
    assert_eq!((cpu.a[0], cpu.a[1]), (0x4015, 0x5013));
    assert_eq!(cpu.pc, 0x1004);
    // MOVE16 (A0)+,$5100.L : absolute destination
    let (mut cpu, mut ram) = machine(&[0xF600, 0x0000, 0x5100]);
    for i in 0..16 {
        ram.0[0x4000 + i] = 0x80 + i as u8;
    }
    cpu.a[0] = 0x4000;
    run(&mut cpu, &mut ram, 1);
    assert_eq!(ram.0[0x5100], 0x80);
    assert_eq!(ram.0[0x510F], 0x8F);
    assert_eq!(cpu.a[0], 0x4010);
    assert_eq!(cpu.pc, 0x1006);
}

#[test]
fn cache_and_mmu_instructions_run_in_supervisor_mode_and_trap_in_user_mode() {
    for (name, w) in [
        ("cinva bc", 0xF4D8u16),
        ("cpusha bc", 0xF4F8),
        ("cinvl dc,(a0)", 0xF448),
        ("cpushl dc,(a0)", 0xF468),
        ("pflush (a0)", 0xF508),
        ("pflushan", 0xF510),
        ("pflusha", 0xF518),
        ("ptestr (a0)", 0xF568),
        ("ptestw (a0)", 0xF548),
    ] {
        assert_eq!(vector_of(&[w]), None, "{name} in supervisor mode");
        let (mut cpu, mut ram) = machine(&[w]);
        cpu.set_sr(0x0000);
        run(&mut cpu, &mut ram, 1);
        assert_eq!(
            (cpu.pc - 0x2000) / 16,
            8,
            "{name} in user mode is a privilege violation"
        );
    }
}

/// A RAM whose `translate` refuses the first access to $5000-$5FFF and records the 040 hooks.
struct Faulty {
    ram: Ram,
    refuse: bool,
    ops: Vec<u16>,
    reg_writes: u32,
}

impl Bus for Faulty {
    fn read(&mut self, a: u32, s: Size, fc: m68k::FunctionCode) -> Result<u32, m68k::BusFault> {
        self.ram.read(a, s, fc)
    }
    fn write(
        &mut self,
        a: u32,
        s: Size,
        v: u32,
        fc: m68k::FunctionCode,
    ) -> Result<(), m68k::BusFault> {
        self.ram.write(a, s, v, fc)
    }
    fn translate(
        &mut self,
        addr: u32,
        _fc: m68k::FunctionCode,
        _write: bool,
    ) -> Result<u32, m68k::BusFault> {
        if self.refuse && (0x5000..0x6000).contains(&addr) {
            self.refuse = false;
            return Err(m68k::BusFault);
        }
        Ok(addr)
    }
    fn mmu_op040(&mut self, _cpu: &mut Cpu, op: u16) {
        self.ops.push(op);
    }
    fn mmu_regs040(&mut self, _regs: &m68k::Regs040) {
        self.reg_writes += 1;
    }
}

#[test]
fn an_access_fault_stacks_a_format_7_frame_and_rte_restarts_the_instruction() {
    // MOVE.L $5000.L,D0 faults once; the handler at vector 2 does RTE, the retry succeeds
    let (mut cpu, ram) = machine(&[0x2039, 0x0000, 0x5000, 0x7001]);
    let mut b = Faulty {
        ram,
        refuse: true,
        ops: vec![],
        reg_writes: 0,
    };
    b.ram.0[0x5000..0x5004].copy_from_slice(&0x1234_5678u32.to_be_bytes());
    b.ram.0[0x2020..0x2022].copy_from_slice(&0x4E73u16.to_be_bytes()); // RTE at the bus error handler (vector 2)
    cpu.step(&mut b);
    assert_eq!(cpu.pc, 0x2020, "bus error vector");
    assert_eq!(cpu.a[7], 0x8000 - 60, "a format 7 frame is 30 words");
    let fmt = u16::from_be_bytes([
        b.ram.0[cpu.a[7] as usize + 6],
        b.ram.0[cpu.a[7] as usize + 7],
    ]);
    assert_eq!(fmt, 0x7000 | 2 << 2);
    cpu.step(&mut b); // RTE
    assert_eq!((cpu.pc, cpu.a[7]), (0x1000, 0x8000));
    cpu.step(&mut b); // the instruction again
    assert_eq!(cpu.d[0], 0x1234_5678);
}

#[test]
fn pflush_ptest_and_movec_reach_the_bus_hooks() {
    // PFLUSHA ; PTESTR (A0) ; MOVEC D0,URP
    let (mut cpu, ram) = machine(&[0xF518, 0xF568, 0x4E7B, 0x0806]);
    let mut b = Faulty {
        ram,
        refuse: false,
        ops: vec![],
        reg_writes: 0,
    };
    for _ in 0..3 {
        cpu.step(&mut b);
    }
    assert_eq!(b.ops, [0xF518, 0xF568]);
    assert_eq!(b.reg_writes, 1);
}

/// Probe p23 in PUAE: an FPU instruction on a 68040 with no FPU stacks a 16-byte format 4 frame (SR, the PC of the next
/// instruction, $402C, the effective address or 0, the PC of the FPU instruction); a line F opcode of no coprocessor stays
/// a plain format 0 frame.
#[test]
fn an_fpu_instruction_without_an_fpu_stacks_format_4() {
    for (words, next, ea) in [
        (vec![0xF280, 0x0000], 0x1004u32, 0u32), // fnop (an FBcc with a zero displacement)
        (vec![0xF200, 0x0480], 0x1004, 0),       // fmove.x fp0,fp1
        (vec![0xF210, 0x4000], 0x1004, 0x4000),  // fmove.l (a0),fp0
        (vec![0xF311], 0x1002, 0x4100),          // fsave (a1)
    ] {
        let (mut cpu, mut ram) = machine(&words);
        cpu.a[0] = 0x4000;
        cpu.a[1] = 0x4100;
        cpu.step(&mut ram);
        assert_eq!(cpu.pc, 0x2000 + 16 * 11, "{words:x?}");
        let sp = cpu.a[7];
        assert_eq!(sp, 0x8000 - 16, "{words:x?}");
        assert_eq!(
            ram.read(sp + 2, Size::Long, m68k::FunctionCode(5)).unwrap(),
            next,
            "{words:x?} next pc"
        );
        assert_eq!(
            ram.read(sp + 6, Size::Word, m68k::FunctionCode(5)).unwrap(),
            0x402C,
            "{words:x?} format"
        );
        assert_eq!(
            ram.read(sp + 8, Size::Long, m68k::FunctionCode(5)).unwrap(),
            ea,
            "{words:x?} ea"
        );
        assert_eq!(
            ram.read(sp + 12, Size::Long, m68k::FunctionCode(5))
                .unwrap(),
            0x1000,
            "{words:x?} fpu insn"
        );
    }
    let (mut cpu, mut ram) = machine(&[0xF000, 0x0000]);
    cpu.step(&mut ram);
    assert_eq!(cpu.a[7], 0x8000 - 8);
    assert_eq!(
        ram.read(cpu.a[7] + 6, Size::Word, m68k::FunctionCode(5))
            .unwrap(),
        0x002C
    );
}
