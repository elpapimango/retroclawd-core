//! The chip as the SNES sees it: a program in the ROM at `$00:8000`, started and read back through `$3000-$34FF`.

use gsu::{Gsu, Mem};

const Z: u16 = 2;
const S: u16 = 8;

/// The chip about to run `code`, with the ROM and the RAM handed over to it.
fn start(code: &[u8]) -> (Gsu, Vec<u8>, Vec<u8>) {
    let mut rom = vec![0u8; 0x8000];
    rom[..code.len()].copy_from_slice(code);
    let mut g = Gsu::default();
    g.write(0x303A, 0x18);
    g.write(0x301E, 0x00);
    g.write(0x301F, 0x80);
    (g, rom, vec![0; 0x2_0000])
}

fn run(code: &[u8]) -> (Gsu, Vec<u8>) {
    let (mut g, rom, mut ram) = start(code);
    let ram_ref = &mut ram;
    g.run(
        100_000,
        &mut Mem {
            rom: &rom,
            ram: ram_ref,
        },
    );
    assert!(!g.running(), "the program did not stop");
    (g, ram)
}

fn status(g: &mut Gsu) -> u16 {
    u16::from(g.read(0x3030, 0)) | u16::from(g.read(0x3031, 0)) << 8
}

#[test]
fn add_with_prefixes() {
    // IBT R1,#10; IBT R2,#32; WITH R1; ADD R2; STOP; NOP
    let (g, _) = run(&[0xA1, 10, 0xA2, 32, 0x21, 0x52, 0x00, 0x01]);
    assert_eq!(g.r[1], 42);
}

#[test]
fn a_branch_counts_from_the_byte_after_the_offset_and_runs_that_byte() {
    // BRA +3; INC R6 (delay slot); IBT R4,#$11 (skipped); IBT R5,#$22; STOP; NOP
    let (g, _) = run(&[0x05, 0x03, 0xD6, 0xA4, 0x11, 0xA5, 0x22, 0x00, 0x01]);
    assert_eq!((g.r[4], g.r[5], g.r[6]), (0, 0x22, 1));
}

#[test]
fn loop_counts_down_r12() {
    // IBT R12,#3; IWT R13,#$8005; INC R1; LOOP; NOP; STOP; NOP
    let (g, _) = run(&[0xAC, 3, 0xFD, 5, 0x80, 0xD1, 0x3C, 0x01, 0x00, 0x01]);
    assert_eq!((g.r[1], g.r[12]), (3, 0));
}

#[test]
fn getb_reads_the_rom_at_r14() {
    // IWT R14,#$8006; GETB; STOP; NOP; data
    let (g, _) = run(&[0xFE, 6, 0x80, 0xEF, 0x00, 0x01, 0x5A]);
    assert_eq!(g.r[0], 0x5A);
}

#[test]
fn multiply_and_flags() {
    // IBT R1,#-3; IBT R2,#5; WITH R1; MULT R2; STOP; NOP
    let (mut g, _) = run(&[0xA1, 0xFD, 0xA2, 5, 0x21, 0x82, 0x00, 0x01]);
    assert_eq!(g.r[1] as i16, -15);
    assert!(status(&mut g) & S != 0);
}

#[test]
fn merge_sets_zero_when_a_high_nibble_is_not_zero() {
    // IWT R7,#hi; IWT R8,#lo; MERGE; STOP; NOP
    let merge = |hi: u8, lo: u8| run(&[0xF7, 0, hi, 0xF8, 0, lo, 0x70, 0x00, 0x01]).0;
    let mut g = merge(0x12, 0x03);
    assert_eq!(g.r[0], 0x1203);
    assert!(status(&mut g) & Z != 0);
    assert!(status(&mut merge(0x02, 0x03)) & Z == 0);
}

#[test]
fn stopping_interrupts_until_the_status_is_read() {
    let (mut g, _) = run(&[0x00, 0x01]);
    assert!(g.irq());
    // the interrupt, and no prefix left standing
    assert_eq!(status(&mut g) & 0x9300, 0x8000);
    assert!(!g.irq());
    // CFGR bit 7 masks it
    let (mut g, rom, mut ram) = start(&[0x00, 0x01]);
    g.write(0x3037, 0x80);
    let ram = &mut ram;
    g.run(1000, &mut Mem { rom: &rom, ram });
    assert!(!g.running() && !g.irq());
}

#[test]
fn clocks_depend_on_the_speed_and_the_cache() {
    // CACHE, then NOPs
    let (mut g, rom, mut ram) = start(&[0x02, 1, 1, 1, 1, 1]);
    let ram = &mut ram;
    let mut mem = Mem { rom: &rom, ram };
    // the NOP left in the pipeline, while CACHE is fetched: 3 cycles of 2 master clocks
    assert_eq!(g.step(&mut mem), 6);
    assert_eq!(g.step(&mut mem), 6);
    // the first fetch from the cache fills 16 bytes, the next ones take a cycle
    assert_eq!(g.step(&mut mem), (16 * 3 + 1) * 2);
    assert_eq!(g.step(&mut mem), 2);
    // 21 MHz: 5 cycles of 1 clock from the ROM, 1 from the cache
    g.write(0x3039, 1);
    assert_eq!(g.step(&mut mem), 1);
    let (mut g, rom, mut ram) = start(&[1, 1]);
    let ram = &mut ram;
    g.write(0x3039, 1);
    assert_eq!(g.step(&mut Mem { rom: &rom, ram }), 5);
}

#[test]
fn it_waits_for_memory_the_snes_holds() {
    let (mut g, rom, mut ram) = start(&[0xD1, 0x00, 0x01]);
    let ram = &mut ram;
    let mut mem = Mem { rom: &rom, ram };
    assert!(g.owns_rom() && g.owns_ram());
    g.write(0x303A, 0x08);
    assert!(!g.owns_rom() && g.owns_ram());
    assert_eq!(g.step(&mut mem), 0);
    g.run(1000, &mut mem);
    assert!(g.running());
    assert_eq!(g.r[1], 0);
    g.write(0x303A, 0x18);
    g.run(1000, &mut mem);
    assert!(!g.running());
    assert_eq!(g.r[1], 1);
    assert_eq!(g.step(&mut mem), 0, "a stopped chip takes no time");
}

#[test]
fn an_empty_cartridge_does_not_panic() {
    let mut g = Gsu::default();
    g.write(0x303A, 0x18);
    g.write(0x301F, 0x80);
    let ram = &mut [];
    g.run(10_000, &mut Mem { rom: &[], ram });
    assert!(!g.running(), "it reads zeros, and 0 is STOP");
}
