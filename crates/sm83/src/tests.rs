use super::*;

/// 64 KB of RAM that counts machine cycles and keeps a log of its accesses.
struct Ram {
    m: Vec<u8>,
    cycles: u32,
    pending: u8,
}

impl Bus for Ram {
    fn read(&mut self, a: u16) -> u8 {
        self.cycles += 1;
        self.m[usize::from(a)]
    }
    fn write(&mut self, a: u16, v: u8) {
        self.cycles += 1;
        self.m[usize::from(a)] = v;
    }
    fn idle(&mut self) {
        self.cycles += 1;
    }
    fn pending(&self) -> u8 {
        self.pending
    }
    fn acknowledge(&mut self, bit: u8) {
        self.pending &= !(1 << bit);
    }
    fn stop(&mut self) -> bool {
        false
    }
}

fn run(code: &[u8], steps: usize) -> (Cpu, Ram) {
    let mut ram = Ram {
        m: vec![0; 0x10000],
        cycles: 0,
        pending: 0,
    };
    ram.m[0x100..0x100 + code.len()].copy_from_slice(code);
    let mut cpu = Cpu {
        pc: 0x100,
        sp: 0xFFFE,
        ..Cpu::default()
    };
    for _ in 0..steps {
        cpu.step(&mut ram);
    }
    (cpu, ram)
}

/// Machine cycles of every opcode with its condition not met, from the published instruction table (0: no instruction, or one that
/// stops the processor).
#[rustfmt::skip]
const CYCLES: [u8; 256] = [
    1,3,2,2,1,1,2,1, 5,2,2,2,1,1,2,1,
    0,3,2,2,1,1,2,1, 3,2,2,2,1,1,2,1,
    2,3,2,2,1,1,2,1, 2,2,2,2,1,1,2,1,
    2,3,2,2,3,3,3,1, 2,2,2,2,1,1,2,1,
    1,1,1,1,1,1,2,1, 1,1,1,1,1,1,2,1,
    1,1,1,1,1,1,2,1, 1,1,1,1,1,1,2,1,
    1,1,1,1,1,1,2,1, 1,1,1,1,1,1,2,1,
    2,2,2,2,2,2,0,2, 1,1,1,1,1,1,2,1,
    1,1,1,1,1,1,2,1, 1,1,1,1,1,1,2,1,
    1,1,1,1,1,1,2,1, 1,1,1,1,1,1,2,1,
    1,1,1,1,1,1,2,1, 1,1,1,1,1,1,2,1,
    1,1,1,1,1,1,2,1, 1,1,1,1,1,1,2,1,
    2,3,3,4,3,4,2,4, 2,4,3,0,3,6,2,4,
    2,3,3,0,3,4,2,4, 2,4,3,0,3,0,2,4,
    3,3,2,0,0,4,2,4, 4,1,4,0,0,0,2,4,
    3,3,2,1,0,4,2,4, 3,2,4,1,0,0,2,4,
];

#[test]
fn every_instruction_takes_its_time_and_the_disassembler_knows_its_length() {
    for op in 0..=255u8 {
        let want = CYCLES[usize::from(op)];
        if want == 0 {
            continue;
        }
        // the flags that make its condition false
        let f = if op & 8 == 0 { Z | C } else { 0 };
        let mut ram = Ram {
            m: vec![0; 0x10000],
            cycles: 0,
            pending: 0,
        };
        ram.m[0x100] = op;
        let mut cpu = Cpu {
            pc: 0x100,
            sp: 0xC000,
            h: 0xC1,
            f,
            ..Cpu::default()
        };
        cpu.step(&mut ram);
        assert_eq!(ram.cycles, u32::from(want), "{op:02X}");
        let jumps = matches!(op, 0x18 | 0xC3 | 0xC9 | 0xCD | 0xD9 | 0xE9) || op & 0xC7 == 0xC7;
        if !jumps {
            let (text, len) = disassemble::disassemble_at(&[op, 0, 0], 0x100);
            assert_eq!(usize::from(cpu.pc) - 0x100, len, "{text}");
        }
    }
    for op in [
        0xD3u8, 0xDB, 0xDD, 0xE3, 0xE4, 0xEB, 0xEC, 0xED, 0xF4, 0xFC, 0xFD,
    ] {
        assert_eq!(run(&[op], 3).0.mode, Mode::Locked, "{op:02X}");
    }
    // taken branches, and the prefix on a register and on memory
    for (code, want) in [
        (&[0x20u8, 0][..], 3),
        (&[0xC2, 0, 1], 4),
        (&[0xC4, 0, 1], 6),
        (&[0xC0], 5),
        (&[0xCB, 0x00], 2),
        (&[0xCB, 0x46], 3),
        (&[0xCB, 0x86], 4),
    ] {
        assert_eq!(run(code, 1).1.cycles, want, "{code:02X?}");
    }
}

/// Adds and subtracts every pair of two-digit decimal numbers.
#[test]
fn decimal_adjust_is_right_for_every_sum_and_difference() {
    let bcd = |v: u32| (v / 10 * 16 + v % 10) as u8;
    for x in 0..100 {
        for y in 0..100 {
            let (cpu, _) = run(&[0x3E, bcd(x), 0xC6, bcd(y), 0x27], 3);
            assert_eq!(
                (cpu.a, cpu.flag(C), cpu.flag(Z)),
                (bcd((x + y) % 100), x + y > 99, (x + y) % 100 == 0)
            );
            let (cpu, _) = run(&[0x3E, bcd(x), 0xD6, bcd(y), 0x27], 3);
            assert_eq!((cpu.a, cpu.flag(C)), (bcd((100 + x - y) % 100), x < y));
        }
    }
}

#[test]
fn flags_of_the_wide_additions() {
    // ld sp,$FFF8; ld hl,sp+8
    let (cpu, _) = run(&[0x31, 0xF8, 0xFF, 0xF8, 0x08], 2);
    assert_eq!((cpu.hl(), cpu.f), (0x0000, H | C));
    let (cpu, _) = run(&[0x31, 0x00, 0x00, 0xE8, 0xFF], 2);
    assert_eq!((cpu.sp, cpu.f), (0xFFFF, 0));
    // ld hl,$8A23; add hl,hl keeps Z
    let (cpu, _) = run(&[0xAF, 0x21, 0x23, 0x8A, 0x29], 3);
    assert_eq!((cpu.hl(), cpu.f), (0x1446, Z | H | C));
    // pop af has no low flags
    let (cpu, _) = run(&[0x01, 0xFF, 0x12, 0xC5, 0xF1], 3);
    assert_eq!(cpu.af(), 0x12F0);
    // rlca clears Z, rlc a sets it
    assert_eq!(run(&[0x07], 1).0.f, 0);
    assert_eq!(run(&[0xCB, 0x07], 1).0.f, Z);
}

#[test]
fn ei_waits_an_instruction_and_an_interrupt_takes_five_cycles() {
    let (mut cpu, mut ram) = run(&[0xFB, 0x00, 0x00], 1);
    ram.pending = 0b10100;
    cpu.step(&mut ram);
    assert_eq!((cpu.pc, cpu.ime), (0x102, true));
    let before = ram.cycles;
    cpu.step(&mut ram);
    assert_eq!(
        (cpu.pc, cpu.ime, ram.cycles - before, ram.pending),
        (0x50, false, 5, 0b10000)
    );
    assert_eq!(cpu.sp, 0xFFFC);
    // ei; di: nothing is taken
    let (mut cpu, mut ram) = run(&[0xFB, 0xF3, 0x00], 1);
    ram.pending = 1;
    cpu.step(&mut ram);
    cpu.step(&mut ram);
    assert_eq!((cpu.pc, cpu.ime), (0x103, false));
}

#[test]
fn halt_wakes_for_any_interrupt_and_reads_a_byte_twice_when_one_already_waits() {
    let (mut cpu, mut ram) = run(&[0x76, 0x3C], 5);
    assert_eq!((cpu.pc, cpu.mode), (0x101, Mode::Halt));
    ram.pending = 4;
    cpu.step(&mut ram);
    assert_eq!((cpu.pc, cpu.a, cpu.mode), (0x102, 1, Mode::Run));
    let mut ram = Ram {
        m: vec![0; 0x10000],
        cycles: 0,
        pending: 4,
    };
    ram.m[0x100..0x103].copy_from_slice(&[0x76, 0x3C, 0x00]);
    let mut cpu = Cpu {
        pc: 0x100,
        ..Cpu::default()
    };
    for _ in 0..3 {
        cpu.step(&mut ram);
    }
    assert_eq!((cpu.pc, cpu.a), (0x102, 2));
}
