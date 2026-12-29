//! What the recorded suite does not reach: the V35's own parts (from NEC's "V25/V35 User's Manual"), repeated instructions
//! that make room, saved states and the disassembler on any bytes.

use v30::{AW, Bus, CW, Cpu, DS0, IX, IY, PS, SP, disassemble::disassemble};

struct Ram(Vec<u8>);

impl Ram {
    fn new(parts: &[(usize, &[u8])]) -> Self {
        let mut ram = vec![0x90; 0x10_0000];
        for (at, bytes) in parts {
            ram[*at..*at + bytes.len()].copy_from_slice(bytes);
        }
        Ram(ram)
    }
}

impl Bus for Ram {
    fn read8(&mut self, addr: u32) -> u8 {
        self.0[addr as usize]
    }
    fn write8(&mut self, addr: u32, value: u8) {
        self.0[addr as usize] = value;
    }
    fn in8(&mut self, _: u16) -> u8 {
        0xFF
    }
    fn out8(&mut self, _: u16, _: u8) {}
    fn interrupt_vector(&mut self) -> u8 {
        0x20
    }
}

/// A processor at 0000:1000 with its stack at 0000:8000.
fn at_1000(mut cpu: Cpu) -> Cpu {
    cpu.s = [0; 4];
    cpu.ip = 0x1000;
    cpu.r[SP] = 0x8000;
    cpu
}

fn steps(cpu: &mut Cpu, bus: &mut Ram, n: usize) {
    for _ in 0..n {
        cpu.step(bus, i32::MAX);
    }
}

/// `mov byte ds0:[offset],value` with DS0 = $FF00, where the V35's registers are after reset (FFE00 to FFFFF).
fn set(offset: u16, value: u8) -> [u8; 5] {
    let [low, high] = (0x0E00 + offset).to_le_bytes();
    [0xC6, 0x06, low, high, value]
}

#[test]
fn reset_starts_at_the_top_of_memory() {
    assert_eq!(Cpu::new().pc(), 0xF_FFF0);
    assert_eq!(Cpu::new_v35(None).pc(), 0xF_FFF0);
}

#[test]
fn a_pin_interrupt_goes_through_its_vector_and_finishes() {
    // INTP1: vector 25. EXIC1 at 14D enables it; the group's priority is in EXIC0 at 14C.
    let program = [
        &set(0x14C, 0x43)[..],
        &set(0x14D, 0x00),
        &[0xFB, 0x90, 0x90, 0x90],
    ]
    .concat();
    // the handler: finish / reti
    let mut bus = Ram::new(&[
        (0x1000, &program),
        (25 * 4, &[0x00, 0x20, 0, 0]),
        (0x2000, &[0x0F, 0x92, 0xCF]),
    ]);
    let mut cpu = at_1000(Cpu::new_v35(None));
    cpu.s[DS0] = 0xFF00;
    steps(&mut cpu, &mut bus, 4);
    let back = cpu.ip;
    cpu.set_intp(1, true);
    steps(&mut cpu, &mut bus, 1);
    assert_eq!(cpu.last_ip, back);
    assert_eq!(cpu.ip, 0x2002, "in the handler, after FINT");
    // the level stays active: only an edge counts
    steps(&mut cpu, &mut bus, 1);
    assert_eq!(cpu.ip, back);
    steps(&mut cpu, &mut bus, 1);
    assert_eq!(cpu.ip, back + 1);
}

#[test]
fn an_interrupt_waits_for_one_of_the_same_priority() {
    let program = [
        &set(0x14C, 0x02)[..],
        &set(0x14D, 0x00),
        &[0xFB, 0x90, 0x90],
    ]
    .concat();
    let handler = [0xFB, 0x90, 0x90, 0x0F, 0x92, 0x90, 0x90];
    let vectors = [[0x00, 0x20, 0, 0], [0x00, 0x30, 0, 0]].concat();
    let mut bus = Ram::new(&[(0x1000, &program), (24 * 4, &vectors), (0x2000, &handler)]);
    let mut cpu = at_1000(Cpu::new_v35(None));
    cpu.s[DS0] = 0xFF00;
    steps(&mut cpu, &mut bus, 4);
    cpu.set_intp(0, true);
    cpu.set_intp(1, true);
    steps(&mut cpu, &mut bus, 4);
    assert_eq!(
        cpu.ip, 0x2005,
        "INTP0's handler runs, interrupts enabled, up to its FINT"
    );
    steps(&mut cpu, &mut bus, 2);
    assert_eq!(cpu.ip, 0x3001, "INTP1 follows once INTP0 is finished");
}

#[test]
fn a_bank_switch_and_back() {
    // brkcs aw / then in the other bank: retrbi
    let mut bus = Ram::new(&[(0x1000, &[0x0F, 0x2D, 0xC0, 0x90]), (0x4000, &[0x0F, 0x91])]);
    let mut cpu = at_1000(Cpu::new_v35(None));
    // bank 3's vector PC, PS and SS in the internal RAM, which the PRC register can hide; write them through it
    let ram = |offset: usize| (0xF_FE00 + 3 * 32 + offset) as u32;
    let program: Vec<u8> = [(2, 0x00), (3, 0x40), (14, 0), (15, 0)]
        .iter()
        .flat_map(|(o, v)| set((ram(*o) - 0xF_FE00) as u16, *v))
        .collect();
    bus.0[0x0F00..0x0F00 + program.len()].copy_from_slice(&program);
    cpu.ip = 0x0F00;
    cpu.s[DS0] = 0xFF00;
    steps(&mut cpu, &mut bus, 4);
    cpu.ip = 0x1000;
    cpu.r[AW] = 3;
    cpu.r[CW] = 0x1234;
    let before = (cpu.r, cpu.s, cpu.psw());
    steps(&mut cpu, &mut bus, 1);
    assert_eq!((cpu.ip, cpu.s[PS]), (0x4000, 0));
    assert_eq!(cpu.psw() >> 12 & 7, 3, "the bank is part of the PSW");
    assert_ne!(cpu.r[CW], 0x1234);
    steps(&mut cpu, &mut bus, 1);
    assert_eq!((cpu.r, cpu.s, cpu.psw()), before);
    assert_eq!(cpu.ip, 0x1003);
}

#[test]
fn a_protected_program_is_decoded_by_its_first_bytes_only() {
    let mut table = [0x90u8; 256];
    table[0x11] = 0xB8; // mov aw,imm
    table[0x22] = 0xF4; // halt
    // the constant after the opcode is as it stands
    let mut bus = Ram::new(&[(0x1000, &[0x11, 0x22, 0x11, 0x22])]);
    let mut cpu = at_1000(Cpu::new_v35(Some(&table)));
    steps(&mut cpu, &mut bus, 1);
    assert_eq!(cpu.r[AW], 0x1122);
    steps(&mut cpu, &mut bus, 1);
    assert!(cpu.halted);
}

#[test]
fn a_repeat_that_makes_room_ends_like_one_that_does_not() {
    let bytes: Vec<u8> = (0..=255).collect();
    let run = |budget: i32| {
        let mut bus = Ram::new(&[(0x1000, &[0x26, 0xF3, 0xA5, 0x90]), (0x5000, &bytes)]);
        let mut cpu = at_1000(Cpu::new());
        (cpu.r[IX], cpu.r[IY], cpu.r[CW]) = (0x5000, 0x6000, 100);
        let mut n = 0;
        while cpu.ip != 0x1003 {
            cpu.step(&mut bus, budget);
            n += 1;
        }
        (cpu.r, bus.0[0x6000..0x60D0].to_vec(), n)
    };
    let (whole, parts) = (run(i32::MAX), run(100));
    assert_eq!((&whole.0, &whole.1), (&parts.0, &parts.1));
    assert_eq!(whole.1[..200], bytes[..200]);
    assert_eq!(whole.2, 1);
    assert!(parts.2 > 10);
}

#[test]
fn a_saved_state_goes_on_the_same() {
    let mut bus = Ram::new(&[
        (0x1000, &[0xF3, 0xA4, 0x40, 0xEB, 0xFD]),
        (0x5000, &[7; 64]),
    ]);
    let mut cpu = at_1000(Cpu::new_v35(Some(&std::array::from_fn(|i| i as u8))));
    (cpu.r[IX], cpu.r[IY], cpu.r[CW]) = (0x5000, 0x6000, 64);
    cpu.step(&mut bus, 60);
    let config = bincode::config::standard();
    let saved = bincode::serde::encode_to_vec(&cpu, config).unwrap();
    let (mut other, _): (Cpu, usize) = bincode::serde::decode_from_slice(&saved, config).unwrap();
    let mut other_bus = Ram(bus.0.clone());
    for _ in 0..50 {
        assert_eq!(cpu.step(&mut bus, 60), other.step(&mut other_bus, 60));
        assert_eq!(
            (cpu.r, cpu.s, cpu.ip, cpu.psw()),
            (other.r, other.s, other.ip, other.psw())
        );
    }
    assert!(bus.0 == other_bus.0);
    assert_ne!(cpu.r[AW], 0);
}

#[test]
fn any_bytes_can_be_disassembled_and_run() {
    let mut seed = 1u32;
    let mut random = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    let bytes: Vec<u8> = (0..0x10_0000).map(|_| random() as u8).collect();
    let mut at = 0;
    while at < bytes.len() {
        // also with the program ending in the middle of an instruction
        let end = bytes.len().min(at + 1 + at % 9);
        let (text, length) = disassemble(&bytes[at..end], at as u16);
        assert!(
            length > 0 && length <= end - at && !text.is_empty(),
            "{text}"
        );
        at += length;
    }
    for mut cpu in [Cpu::new(), Cpu::new_v35(None)] {
        let mut bus = Ram(bytes.clone());
        for n in 0..300_000u32 {
            if n % 64 == 0 {
                cpu.s[PS] = random() as u16;
                cpu.halted = false;
                cpu.set_intp((n / 64 % 3) as usize, n & 64 != 0);
                cpu.set_int(n & 128 != 0);
            }
            let clocks = cpu.step(&mut bus, 500);
            assert!(
                clocks > 0,
                "{clocks} clocks at {:04X}:{:04X}, now {:X}",
                cpu.s[PS],
                cpu.last_ip,
                cpu.pc()
            );
        }
    }
}

#[test]
fn a_segment_of_prefixes_does_not_hold_the_step() {
    for prefix in [0x26, 0x2E, 0x36, 0x3E, 0x64, 0x65, 0xF0, 0xF2, 0xF3] {
        let mut bus = Ram(vec![prefix; 0x10_0000]);
        for mut cpu in [Cpu::new(), Cpu::new_v35(None)] {
            for _ in 0..3 {
                assert!(cpu.step(&mut bus, 500) > 0);
            }
            assert!(cpu.valid());
        }
    }
}
