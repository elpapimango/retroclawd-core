//! The 68008: the 68000 instruction set on an 8-bit data bus (data sheet: every word is two byte cycles, every long four).

use m68k::{Bus, Cpu, Model, Size};

/// A RAM that records every access as (address, size, is_write).
struct Ram {
    mem: Vec<u8>,
    log: Vec<(u32, Size, bool)>,
}

impl Bus for Ram {
    fn read(
        &mut self,
        addr: u32,
        size: Size,
        _fc: m68k::FunctionCode,
    ) -> Result<u32, m68k::BusFault> {
        Ok({
            self.log.push((addr, size, false));
            (0..size.bytes() as usize)
                .fold(0u32, |v, i| v << 8 | self.mem[addr as usize + i] as u32)
        })
    }
    fn write(
        &mut self,
        addr: u32,
        size: Size,
        value: u32,
        _fc: m68k::FunctionCode,
    ) -> Result<(), m68k::BusFault> {
        self.log.push((addr, size, true));
        let n = size.bytes() as usize;
        for i in 0..n {
            self.mem[addr as usize + i] = (value >> (8 * (n - 1 - i))) as u8;
        }
        Ok(())
    }
}

fn machine(words: &[u16]) -> (Cpu, Ram) {
    let mut ram = Ram {
        mem: vec![0; 0x40_0000],
        log: Vec::new(),
    };
    for (i, w) in words.iter().enumerate() {
        ram.mem[0x1000 + 2 * i] = (w >> 8) as u8;
        ram.mem[0x1001 + 2 * i] = *w as u8;
    }
    for v in 0..64usize {
        let h = 0x2000 + 16 * v as u32;
        ram.mem[v * 4..v * 4 + 4].copy_from_slice(&h.to_be_bytes());
    }
    let mut cpu = Cpu::new(Model::M68008);
    cpu.a[7] = 0x8000;
    cpu.isp = 0x8000;
    cpu.pc = 0x1000;
    (cpu, ram)
}

#[test]
fn model_orders_between_68000_and_68010() {
    assert!(Model::M68000 < Model::M68008 && Model::M68008 < Model::M68010);
    assert!(!Model::M68008.at_least_010());
}

#[test]
fn every_access_reaches_the_bus_as_bytes_in_address_order() {
    // MOVE.L #$11223344,$3000.L ; the long write is four byte writes
    let (mut cpu, mut ram) = machine(&[0x23FC, 0x1122, 0x3344, 0x0000, 0x3000]);
    cpu.step(&mut ram);
    assert!(
        ram.log.iter().all(|&(_, s, _)| s == Size::Byte),
        "{:?}",
        ram.log
    );
    let writes: Vec<_> = ram.log.iter().filter(|x| x.2).map(|x| x.0).collect();
    assert_eq!(writes, [0x3000, 0x3001, 0x3002, 0x3003]);
    assert_eq!(&ram.mem[0x3000..0x3004], &[0x11, 0x22, 0x33, 0x44]);
}

#[test]
fn an_odd_word_access_is_no_address_error() {
    // MOVE.W $3001.L,D0 reads two bytes at $3001 and $3002
    let (mut cpu, mut ram) = machine(&[0x3039, 0x0000, 0x3001]);
    ram.mem[0x3001] = 0xAB;
    ram.mem[0x3002] = 0xCD;
    cpu.step(&mut ram);
    assert_eq!(cpu.d[0] & 0xFFFF, 0xABCD);
    assert_eq!(cpu.pc, 0x1006);
}

#[test]
fn an_instruction_costs_four_clocks_a_byte_cycle() {
    // MOVE.W D1,D0 is 4 clocks on a 68000 (one fetch) and 8 on a 68008 (the fetch is two byte cycles)
    let (mut cpu, mut ram) = machine(&[0x3001]);
    assert_eq!(cpu.step(&mut ram), 8);
}

#[test]
fn addresses_are_22_bits_by_default_and_the_mask_is_settable() {
    let (mut cpu, mut ram) = machine(&[0x1039, 0x0040, 0x3000]); // MOVE.B $403000.L,D0
    ram.mem[0x3000] = 0x5A;
    cpu.step(&mut ram);
    assert_eq!(
        cpu.d[0] & 0xFF,
        0x5A,
        "bit 22 of the address is not on the pins"
    );
    let (mut cpu, mut ram) = machine(&[0x1039, 0x0010, 0x3000]); // MOVE.B $103000.L,D0
    ram.mem[0x3000] = 0x6B;
    cpu.address_mask = 0xF_FFFF; // the 48-pin package: 20 address lines
    cpu.step(&mut ram);
    assert_eq!(cpu.d[0] & 0xFF, 0x6B);
}
