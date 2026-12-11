//! The Ricoh 2A03 (NES) is a 6502 without decimal mode.

use machine::Bus;
use mos6502::Cpu;

struct Ram(Vec<u8>);

impl Bus for Ram {
    fn read(&mut self, addr: u16) -> u8 {
        self.0[addr as usize]
    }
    fn write(&mut self, addr: u16, val: u8) {
        self.0[addr as usize] = val;
    }
}

fn run(mut cpu: Cpu, program: &[u8]) -> Cpu {
    let mut ram = Ram(vec![0; 0x10000]);
    ram.0[0x200..0x200 + program.len()].copy_from_slice(program);
    cpu.pc = 0x200;
    for _ in 0..program.len() {
        if cpu.pc as usize >= 0x200 + program.len() {
            break;
        }
        cpu.step(&mut ram);
    }
    cpu
}

// SED; LDA #$09; CLC; ADC #$01
const ADD: [u8; 6] = [0xF8, 0xA9, 0x09, 0x18, 0x69, 0x01];
// SED; LDA #$10; SEC; SBC #$01
const SUB: [u8; 6] = [0xF8, 0xA9, 0x10, 0x38, 0xE9, 0x01];

#[test]
fn the_nmos_core_adds_in_decimal_when_d_is_set() {
    assert_eq!(run(Cpu::new(), &ADD).a, 0x10);
    assert_eq!(run(Cpu::new(), &SUB).a, 0x09);
}

#[test]
fn the_2a03_adds_in_binary_but_keeps_the_flag() {
    let cpu = run(Cpu::ricoh_2a03(), &ADD);
    assert_eq!(cpu.a, 0x0A);
    assert_ne!(cpu.p & 0x08, 0, "D is still set");
    assert_eq!(run(Cpu::ricoh_2a03(), &SUB).a, 0x0F);
}

#[test]
fn old_saved_states_without_the_field_still_load() {
    let cpu = Cpu::new();
    let mut v = serde_json::to_value(cpu).unwrap();
    v.as_object_mut().unwrap().remove("decimal");
    let back: Cpu = serde_json::from_value(v).unwrap();
    assert!(back.decimal);
}

/// The serialised fields are the published ones, in order: a positional format (bincode, which the machines' save
/// states use) reads old states only while no field is added. `decimal` is a property of the chip variant, not of a
/// saved moment, so the machine that is a 2A03 sets it again after loading a state; a state loaded without it is an NMOS
/// 6502. Found when the C64's layout guard failed after 0.1.2 serialised the field (2026-12-11).
#[test]
fn the_variant_flag_is_not_part_of_the_serialised_registers() {
    for cpu in [Cpu::new(), Cpu::ricoh_2a03()] {
        let v = serde_json::to_value(cpu).unwrap();
        let keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        let mut sorted = keys.clone();
        sorted.sort_unstable();
        assert_eq!(
            sorted,
            [
                "a",
                "halted",
                "irq_pending",
                "nmi_pending",
                "p",
                "pc",
                "sp",
                "x",
                "y"
            ],
        );
        assert!(!keys.contains(&"decimal"));
    }
    // a 2A03 state loads as an NMOS 6502 until the machine says otherwise
    let v = serde_json::to_value(Cpu::ricoh_2a03()).unwrap();
    assert!(serde_json::from_value::<Cpu>(v).unwrap().decimal);
}

// SED; LDA #$FF; SEC; ARR #$FF
const ARR: [u8; 6] = [0xF8, 0xA9, 0xFF, 0x38, 0x6B, 0xFF];

#[test]
fn the_2a03_does_arr_in_binary_even_with_d_set() {
    let cpu = run(Cpu::ricoh_2a03(), &ARR);
    assert_eq!(cpu.a, 0xFF);
    assert_eq!(cpu.p & 0x41, 0x01, "C from bit 6, V = bit 6 xor bit 5");
    // the NMOS part applies its decimal corrections
    assert_ne!(run(Cpu::new(), &ARR).a, 0xFF);
}
