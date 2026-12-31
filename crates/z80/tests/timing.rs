//! Every instruction's T-states against the tables of the Z80 CPU User Manual (Zilog UM0080; the undocumented ones as in Sean
//! Young's "The Undocumented Z80 Documented"). `LD (IX+d),n` was 22 instead of 19 here until 2026-12-31 and made every machine with
//! a Z80 run it too slowly; the loaders of several Master System games showed it.

use z80::{Bus, Cpu};

struct Flat {
    ram: Vec<u8>,
}

impl Bus for Flat {
    fn read(&mut self, addr: u16) -> u8 {
        self.ram[usize::from(addr)]
    }
    fn write(&mut self, addr: u16, value: u8) {
        self.ram[usize::from(addr)] = value;
    }
}

/// The clocks of the instruction `code` with these flags.
fn cost(code: &[u8], f: u8, b: u8, bc: Option<u16>) -> u32 {
    let mut bus = Flat {
        ram: vec![0; 0x10000],
    };
    bus.ram[..code.len()].copy_from_slice(code);
    let mut cpu = Cpu::new();
    cpu.af = 0x0100 | u16::from(f);
    cpu.bc = bc.unwrap_or(u16::from(b) << 8 | 5);
    (cpu.de, cpu.hl, cpu.ix, cpu.iy, cpu.sp) = (0x5000, 0x4000, 0x4100, 0x4200, 0x8000);
    u32::from(cpu.step(&mut bus))
}

/// The unprefixed instructions, a conditional one as when its condition fails; 0 is a prefix.
#[rustfmt::skip]
const BASE: [u32; 256] = [
     4, 10,  7,  6,  4,  4,  7,  4,  4, 11,  7,  6,  4,  4,  7,  4,
     8, 10,  7,  6,  4,  4,  7,  4, 12, 11,  7,  6,  4,  4,  7,  4,
     7, 10, 16,  6,  4,  4,  7,  4,  7, 11, 16,  6,  4,  4,  7,  4,
     7, 10, 13,  6, 11, 11, 10,  4,  7, 11, 13,  6,  4,  4,  7,  4,
     4,  4,  4,  4,  4,  4,  7,  4,  4,  4,  4,  4,  4,  4,  7,  4,
     4,  4,  4,  4,  4,  4,  7,  4,  4,  4,  4,  4,  4,  4,  7,  4,
     4,  4,  4,  4,  4,  4,  7,  4,  4,  4,  4,  4,  4,  4,  7,  4,
     7,  7,  7,  7,  7,  7,  4,  7,  4,  4,  4,  4,  4,  4,  7,  4,
     4,  4,  4,  4,  4,  4,  7,  4,  4,  4,  4,  4,  4,  4,  7,  4,
     4,  4,  4,  4,  4,  4,  7,  4,  4,  4,  4,  4,  4,  4,  7,  4,
     4,  4,  4,  4,  4,  4,  7,  4,  4,  4,  4,  4,  4,  4,  7,  4,
     4,  4,  4,  4,  4,  4,  7,  4,  4,  4,  4,  4,  4,  4,  7,  4,
     5, 10, 10, 10, 10, 11,  7, 11,  5, 10, 10,  0, 10, 17,  7, 11,
     5, 10, 10, 11, 10, 11,  7, 11,  5,  4, 10, 11, 10,  0,  7, 11,
     5, 10, 10, 19, 10, 11,  7, 11,  5,  4, 10,  4, 10,  0,  7, 11,
     5, 10, 10,  4, 10, 11,  7, 11,  5,  6, 10,  4, 10,  0,  7, 11,
];

/// Whether an unprefixed instruction works on `(HL)`, so that DD and FD make it work on `(IX+d)`.
fn uses_hl_memory(op: u8) -> bool {
    matches!(op, 0x34..=0x36)
        || (matches!(op, 0x40..=0x7F) && op != 0x76 && (op & 7 == 6 || op & 0x38 == 0x30))
        || (matches!(op, 0x80..=0xBF) && op & 7 == 6)
}

/// The flags that make the condition of `op` (bits 3-5) true or false.
fn flags(op: u8, met: bool) -> u8 {
    let bit = [0x40, 0x01, 0x04, 0x80][usize::from(op >> 4 & 3)];
    if (op & 8 != 0) == met { bit } else { 0 }
}

#[test]
fn every_instruction_takes_the_manuals_time() {
    let mut wrong = Vec::new();
    let mut check = |name: String, code: &[u8], f: u8, b: u8, bc: Option<u16>, want: u32| {
        let t = cost(code, f, b, bc);
        if t != want {
            wrong.push(format!("{name}: {t}, not {want}"));
        }
    };
    for op in 0..=255u8 {
        let base = BASE[usize::from(op)];
        if base != 0 {
            // jr cc and ret/jp/call cc
            let cond = match op {
                0x20 | 0x28 | 0x30 | 0x38 => Some((op & 0x18, 12)),
                _ if op >= 0xC0 && op & 7 == 0 => Some((op, 11)),
                _ if op >= 0xC0 && op & 7 == 2 => Some((op, 10)),
                _ if op >= 0xC0 && op & 7 == 4 => Some((op, 17)),
                _ => None,
            };
            let no = cond.map_or(0, |(c, _)| flags(c, false));
            check(format!("{op:02X}"), &[op, 5, 0x40], no, 1, None, base);
            if let Some((c, taken)) = cond {
                check(
                    format!("{op:02X} taken"),
                    &[op, 5, 0x40],
                    flags(c, true),
                    1,
                    None,
                    taken,
                );
            }
            for prefix in [0xDDu8, 0xFD] {
                let want = match op {
                    0x34 | 0x35 => 23,
                    0x36 => 19,
                    _ if uses_hl_memory(op) => 19,
                    _ => base + 4,
                };
                check(
                    format!("{prefix:02X}{op:02X}"),
                    &[prefix, op, 5, 0x40],
                    no,
                    1,
                    None,
                    want,
                );
            }
        }
        let memory = op & 7 == 6;
        let bit = op & 0xC0 == 0x40;
        let want = match (memory, bit) {
            (false, _) => 8,
            (true, true) => 12,
            (true, false) => 15,
        };
        check(format!("CB{op:02X}"), &[0xCB, op], 0, 1, None, want);
        for prefix in [0xDDu8, 0xFD] {
            let want = if bit { 20 } else { 23 };
            check(
                format!("{prefix:02X}CB d {op:02X}"),
                &[prefix, 0xCB, 5, op],
                0,
                1,
                None,
                want,
            );
        }
        let ed = match (op, op & 0xC7) {
            (0x47 | 0x4F | 0x57 | 0x5F, _) => 9,
            (0x67 | 0x6F, _) => 18,
            (0x77 | 0x7F, _) => 8,
            (0x40..=0x7F, 0x40 | 0x41) => 12,
            (0x40..=0x7F, 0x42) => 15,
            (0x40..=0x7F, 0x43) => 20,
            (0x40..=0x7F, 0x45) => 14,
            (0x40..=0x7F, _) => 8,
            // one block step; the repeating ones as at their last step
            (0xA0..=0xA3 | 0xA8..=0xAB | 0xB0..=0xB3 | 0xB8..=0xBB, _) => 16,
            _ => 8,
        };
        check(
            format!("ED{op:02X}"),
            &[0xED, op],
            0,
            1,
            matches!(op & 3, 0 | 1).then_some(1),
            ed,
        );
        if matches!(op, 0xB0..=0xB3 | 0xB8..=0xBB) {
            check(
                format!("ED{op:02X} again"),
                &[0xED, op],
                0,
                2,
                Some(0x0205),
                21,
            );
        }
    }
    check("10 taken".to_string(), &[0x10, 5], 0, 2, None, 13);
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
