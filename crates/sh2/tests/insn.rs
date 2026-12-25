//! Every in-line instruction on 64 sets of operands: the program `data/insn.bin` (retroclawd,
//! `machines/sega/scenarios/32x/insn_sh2.s`) runs from SDRAM as on a 32X and sends four checksums an instruction; `data/insn.txt`
//! holds what it sends in MAME 0.289. PicoDrive 2.05 agrees on all but the rows below and two more (312 and 525), where
//! this core gives MAME's result.

use sh2::{Bus, Cpu, Size};

const PROGRAM: &[u8] = include_bytes!("data/insn.bin");
const WANT: &str = include_str!("data/insn.txt");
/// Where the program's list of opcodes starts.
const MASTER: u32 = 0x0600_0404;

/// MAC.W and MAC.L with S = 1, on which the two references disagree with each other as well: this core follows the text of the
/// Programming Manual (sections 6.29, 6.31: the range is $FFFF800000000000 to $00007FFFFFFFFFFF, an overflow of MAC.W sets the
/// lowest bit of MACH); see `multiplications_and_accumulation` in `cpu.rs`.
const SATURATING: [usize; 7] = [161, 237, 449, 1053, 1057, 1061, 1065];

struct Machine {
    ram: Vec<u8>,
    data: u32,
    sent: Vec<u32>,
    number: u32,
    over: bool,
}

impl Bus for Machine {
    fn read(&mut self, addr: u32, size: Size, now: u64) -> (u32, u64) {
        let v = match addr {
            // the 68000 answers at once with the number of the long it got
            0x4022 => self.number,
            0x4020 => 0,
            _ => (0..size.bytes()).fold(0, |v, i| {
                v << 8 | u32::from(self.ram[(addr + i) as usize & 0x3FFFF])
            }),
        };
        (v, now + 1)
    }

    fn write(&mut self, addr: u32, size: Size, value: u32, now: u64) -> u64 {
        match addr {
            0x4028 => self.data = value,
            0x4020 if value == 0xFFFF => self.over = true,
            0x4020 => {
                self.number = value;
                self.sent.push(self.data);
            }
            _ => {
                for i in 0..size.bytes() {
                    self.ram[(addr + i) as usize & 0x3FFFF] =
                        (value >> (8 * (size.bytes() - 1 - i))) as u8;
                }
            }
        }
        now + 1
    }
}

#[test]
fn every_instruction_gives_what_the_references_give() {
    let mut m = Machine {
        ram: vec![0; 0x40000],
        data: 0,
        sent: Vec::new(),
        number: 0,
        over: false,
    };
    m.ram[..PROGRAM.len()].copy_from_slice(PROGRAM);
    let mut cpu = Cpu::new(false);
    cpu.jump(MASTER);
    cpu.vbr = 0x0600_0000;
    while !m.over {
        cpu.step(&mut m);
        assert!(cpu.t < 1 << 30, "the program does not end");
    }
    let want: Vec<u32> = WANT
        .lines()
        .map(|l| u32::from_str_radix(l, 16).unwrap())
        .collect();
    let list = PROGRAM.len() - 4 * (want.len() / 4 + 1);
    let mut bad = String::new();
    for (i, (got, want)) in m.sent.iter().zip(&want).enumerate() {
        if got != want && !SATURATING.contains(&i) {
            let at = list + i / 4 * 4;
            let (text, _) = sh2::disassemble::disassemble(&PROGRAM[at..at + 2], 0);
            bad += &format!("{i}: {text}: {got:08X}, not {want:08X}\n");
        }
    }
    assert!(bad.is_empty(), "{bad}");
    assert_eq!(m.sent.len(), want.len());
}
