//! The chip on a cartridge, through the SNES's side of the bus and through programs the second processor runs.

use sa1::{Mem, Sa1};

struct Cart {
    rom: Vec<u8>,
    ram: Vec<u8>,
    sa1: Sa1,
}

impl Cart {
    fn new() -> Self {
        Cart {
            rom: vec![0; 0x40_0000],
            ram: vec![0; 0x4_0000],
            sa1: Sa1::default(),
        }
    }

    fn write(&mut self, addr: u32, v: u8) {
        let mut mem = Mem {
            rom: &self.rom,
            bw: &mut self.ram,
        };
        self.sa1
            .snes_write(&mut mem, (addr >> 16) as u8, addr as u16, v);
    }

    fn write_all(&mut self, addr: u32, bytes: &[u8]) {
        for (i, &b) in bytes.iter().enumerate() {
            self.write(addr + i as u32, b);
        }
    }

    fn read(&mut self, addr: u32) -> u8 {
        let mut mem = Mem {
            rom: &self.rom,
            bw: &mut self.ram,
        };
        self.sa1
            .snes_read(&mut mem, (addr >> 16) as u8, addr as u16, 0xEE)
            .unwrap()
    }

    fn run(&mut self, clocks: u64) {
        let mut mem = Mem {
            rom: &self.rom,
            bw: &mut self.ram,
        };
        self.sa1.run(clocks, &mut mem);
    }

    /// Lets the second processor run `program` from ROM offset 0, with all its writes enabled, until it stops.
    fn run_program(&mut self, program: &[u8]) {
        self.rom[..program.len()].copy_from_slice(program);
        self.write(0x222A, 0xFF);
        self.write(0x2227, 0x80);
        self.write_all(0x2203, &[0x00, 0x80]);
        self.write(0x2200, 0x00);
        self.run(10_000);
        assert!(self.sa1.cpu.stopped, "the program ends in STP");
    }
}

#[test]
fn it_runs_a_program_from_its_reset_vector() {
    let mut c = Cart::new();
    c.write_all(0x2203, &[0x00, 0x80]);
    c.run(1000);
    assert!(!c.sa1.cpu.stopped, "held in reset until CCNT clears bit 5");
    // LDA #$42; STA $3000; STP
    c.run_program(&[0xA9, 0x42, 0x8D, 0x00, 0x30, 0xDB]);
    assert_eq!(c.read(0x3000), 0x42);
}

#[test]
fn the_ram_is_protected_until_enabled_and_shared() {
    let mut c = Cart::new();
    c.write(0x3000, 0x11);
    assert_eq!(c.read(0x3000), 0);
    c.write(0x2229, 0x01);
    c.write(0x3000, 0x11);
    assert_eq!(c.read(0x3000), 0x11);
    // the second processor also sees it at $0000. LDA $0000; STA $3001; STP
    c.run_program(&[0xAD, 0x00, 0x00, 0x8D, 0x01, 0x30, 0xDB]);
    assert_eq!(c.read(0x3001), 0x11);
}

#[test]
fn messages_and_interrupts_cross_over() {
    let mut c = Cart::new();
    // to the SA-1: message 5 and an interrupt
    c.write(0x2200, 0xA5);
    assert_eq!(c.read(0x2301), 0x85);
    c.write(0x220B, 0x80);
    assert_eq!(c.read(0x2301) & 0x80, 0);
    // to the SNES: message 9 and an interrupt, enabled by SIE
    c.write(0x2209, 0x89);
    assert_eq!(c.read(0x2300), 0x89);
    assert!(!c.sa1.irq());
    c.write(0x2201, 0x80);
    assert!(c.sa1.irq());
    c.write(0x2202, 0x80);
    assert!(!c.sa1.irq());
}

#[test]
fn the_snes_vectors_can_come_from_the_registers() {
    let mut c = Cart::new();
    c.rom[0x7FEA..0x7FF0].copy_from_slice(&[0x11, 0x22, 0, 0, 0x33, 0x44]);
    c.write_all(0x220C, &[0x34, 0x12, 0x78, 0x56]);
    let vectors = |c: &mut Cart| [0xFFEA, 0xFFEB, 0xFFEE, 0xFFEF].map(|a| c.read(a));
    assert_eq!(vectors(&mut c), [0x11, 0x22, 0x33, 0x44]);
    c.write(0x2209, 0x10);
    assert_eq!(vectors(&mut c), [0x34, 0x12, 0x33, 0x44]);
    c.write(0x2209, 0x40);
    assert_eq!(vectors(&mut c), [0x11, 0x22, 0x78, 0x56]);
}

#[test]
fn rom_banking() {
    let mut c = Cart::new();
    c.rom[0x10_8000] = 0xAB;
    c.rom[0x20_0000] = 0xCD;
    // at power-on $C0 is the first megabyte and $D0 the second
    assert_eq!(c.read(0xD0_8000), 0xAB);
    assert_eq!(c.read(0x00_8000), 0x00);
    // the third at $C0; with bit 7 the LoROM banks follow
    c.write(0x2220, 0x02);
    assert_eq!((c.read(0xC0_0000), c.read(0x00_8000)), (0xCD, 0x00));
    c.write(0x2220, 0x82);
    assert_eq!((c.read(0xC0_0000), c.read(0x00_8000)), (0xCD, 0xCD));
}

#[test]
fn multiply_divide_and_cumulative_sum() {
    let mut c = Cart::new();
    let operands = |c: &mut Cart, a: i16, b: u16| {
        c.write_all(0x2251, &a.to_le_bytes());
        c.write_all(0x2253, &b.to_le_bytes());
    };
    let result =
        |c: &mut Cart| (0..5).fold(0u64, |v, i| v | u64::from(c.read(0x2306 + i)) << (8 * i));
    c.write(0x2250, 0);
    operands(&mut c, -3, 5);
    assert_eq!(result(&mut c) as u32 as i32, -15);
    c.write(0x2250, 1);
    operands(&mut c, 100, 7);
    assert_eq!(result(&mut c), 2 << 16 | 14);
    // writing the mode with bit 1 clears the sum; later products add to it
    c.write(0x2250, 2);
    operands(&mut c, 1000, 1000);
    operands(&mut c, 1000, 1000);
    assert_eq!(result(&mut c), 2_000_000);
    assert_eq!(c.read(0x230B), 0);
}

#[test]
fn the_bit_reader_steps_through_the_rom() {
    let mut c = Cart::new();
    c.rom[..4].copy_from_slice(&[0x21, 0x43, 0x65, 0x87]);
    // four bits at a time, stepping when the high byte is read
    c.write(0x2258, 0x84);
    c.write_all(0x2259, &[0x00, 0x80, 0x00]);
    let mut nibbles = [0; 6];
    for n in &mut nibbles {
        *n = c.read(0x230C) & 15;
        c.read(0x230D);
    }
    assert_eq!(nibbles, [1, 2, 3, 4, 5, 6]);
}

#[test]
fn dma_goes_to_either_ram_and_interrupts() {
    let mut c = Cart::new();
    for i in 0..16 {
        c.rom[0x1000 + i] = 0xA0 + i as u8;
    }
    // ROM $00:9000 to $0040 of the chip's RAM: the write of the middle address byte starts it
    c.write(0x2230, 0x80);
    c.write_all(0x2232, &[0x00, 0x90, 0x00]);
    c.write_all(0x2238, &[16, 0]);
    c.write_all(0x2235, &[0x40, 0x00]);
    assert_eq!((c.read(0x3040), c.read(0x304F)), (0xA0, 0xAF));
    assert_eq!(c.read(0x2301) & 0x20, 0x20);
    // to the battery RAM (bit 2): the last address byte does
    c.write(0x2230, 0x84);
    c.write_all(0x2235, &[0x00, 0x01]);
    assert_eq!(c.ram[0x1_0100], 0);
    c.write(0x2237, 0x01);
    assert_eq!((c.ram[0x1_0100], c.ram[0x1_010F]), (0xA0, 0xAF));
}

#[test]
fn the_bitmap_view_packs_pixels() {
    let mut c = Cart::new();
    // 4 bits per pixel, the low nibble first. LDA #3; STA $600000; LDA #$C; STA $600001; LDA $600001; STA $3000; STP
    c.run_program(&[
        0xA9, 3, 0x8F, 0, 0, 0x60, 0xA9, 0x0C, 0x8F, 1, 0, 0x60, 0xAF, 1, 0, 0x60, 0x8D, 0x00,
        0x30, 0xDB,
    ]);
    assert_eq!((c.ram[0], c.read(0x3000)), (0xC3, 0x0C));
    // 2 bits per pixel. LDA #2; STA $600004; LDA #1; STA $600007; STP
    let mut c = Cart::new();
    c.write(0x223F, 0x80);
    c.run_program(&[0xA9, 2, 0x8F, 4, 0, 0x60, 0xA9, 1, 0x8F, 7, 0, 0x60, 0xDB]);
    assert_eq!(c.ram[1], 0x42);
}

#[test]
fn conversion_one_shows_the_snes_a_bitmap_as_tiles() {
    let mut c = Cart::new();
    // 2 bits per pixel, one tile wide: row 0 = pixels 1,0,0,0,0,0,0,2; row 1 starts with a 3
    c.ram[..3].copy_from_slice(&[0x01, 0x80, 0x03]);
    c.write(0x2230, 0xB0);
    c.write(0x2231, 0x02);
    c.write_all(0x2232, &[0, 0, 0]);
    assert_eq!(c.read(0x40_0000), 0x01, "not converted yet");
    c.write_all(0x2235, &[0, 0]);
    let tile = [0, 1, 2, 3].map(|i| c.read(0x40_0000 + i));
    assert_eq!(tile, [0x80, 0x01, 0x80, 0x80]);
    assert_eq!(c.read(0x2300) & 0x20, 0x20);
    c.write(0x2231, 0x80);
    assert_eq!(c.read(0x40_0000), 0x01, "and the end is told");
}

#[test]
fn conversion_two_turns_the_register_file_into_a_tile_row() {
    let mut c = Cart::new();
    c.write(0x2230, 0xA0);
    c.write(0x2231, 0x02);
    c.write_all(0x2235, &[0x00, 0x00]);
    c.write_all(0x2240, &[1, 0, 0, 0, 0, 0, 0, 2]);
    assert_eq!((c.read(0x3000), c.read(0x3001)), (0x80, 0x01));
}

#[test]
fn the_timer_interrupts_at_its_position() {
    let mut c = Cart::new();
    c.write_all(0x2212, &[100, 0, 20, 0]);
    c.write(0x2210, 0x03);
    c.write(0x2211, 0);
    // 341 dots of 4 clocks a line
    let to = (20 * 341 + 100) * 4;
    c.run(to - 4);
    assert_eq!(c.read(0x2301) & 0x40, 0);
    c.run(4);
    assert_eq!(c.read(0x2301) & 0x40, 0x40);
}

#[test]
fn a_cartridge_without_battery_ram_does_not_panic() {
    let mut c = Cart::new();
    c.ram.clear();
    c.write(0x2226, 0x80);
    c.write(0x40_0000, 1);
    assert_eq!(c.read(0x40_0000), 0);
}
