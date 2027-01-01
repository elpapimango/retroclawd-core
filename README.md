# retroclawd-core

The CPU cores and file-format libraries shared by [retroclawd](https://github.com/elpapimango/retroclawd) (the emulator) and
[retroclawd-tools](https://github.com/elpapimango/retroclawd-tools) (assembler, disassembler, disk, tape, snapshot and CHD tools).

Every crate is published on crates.io as `rc-<name>` and imported under its short name: in `Cargo.toml`
`z80 = { package = "rc-z80", version = "0.1" }`, in code `use z80::...`.

| Kind | Crates |
|---|---|
| CPU cores | `rc-z80`, `rc-mos6502` (with the Ricoh 2A03 variant), `rc-huc6280`, `rc-w65c816` (the SNES CPU), `rc-spc700` (the SNES sound CPU), `rc-sm83` (the Game Boy's processor, exact to the machine cycle), `rc-m68k` (the whole 68k family: 68000, 68008, 68010, 68020, 68030 and 68040 integer units, with a bus-cycle-exact engine for the 68000 in its module `m68000`; the former `rc-mc68000` crate is no longer developed, last version 0.1.1), `rc-m68881` (the 68881/68882 FPU and the 68040's built-in FPU, a coprocessor for `rc-m68k`), `rc-pmmu` (the 68030's on-chip paged MMU) and `rc-mmu040` (the 68040's MMUs), both through `rc-m68k`'s address translation hook, `rc-sh2` (the Hitachi SH7604 of the Sega 32X, with its cache, DMA controller, divider and timers), `rc-v30` (the NEC V30 and V35 of many arcade boards), `rc-gsu` (Super FX) and `rc-sa1` (the SNES SA-1: a second 65C816 with its mapper, DMA and math unit), and `rc-machine`, the bus and register traits they share. Each has a disassembler the assemblers build their tables from |
| Disk and tape | `rc-dsk`, `rc-zx-tape`, `rc-d64`, `rc-d71`, `rc-d81`, `rc-g64`, `rc-cbm-dos`, `rc-c64-tape`, `rc-msx-cas`, `rc-chd` |
| Cartridge and snapshot | `rc-c64-cartridge`, `rc-cpc-cartridge`, `rc-cpc-snapshot`, `rc-z80-snapshot`, `rc-sna-snapshot`, `rc-szx-snapshot`, `rc-zx81-snapshot`, `rc-atari-media`, `rc-ines` (NES), `rc-sfc` (SNES) |
| Executables and disks of other machines | `rc-amiga` (hunk executables, ADF disks with OFS and FFS), `rc-x68k` (Human68k `.X`, XDF/DIM floppies) |

## Accuracy

- `rc-w65c816` passes the whole SingleStepTests 65816 suite (5,080,400 cases, final state, memory and cycle counts).
- `rc-sm83` passes the SingleStepTests SM83 suite (499,000 cases, final state, memory and every cycle's access) except `STOP`, which
  the suite counts as one byte and Pan Docs as two (see its `tests/singlestep.rs`).
- `rc-spc700` passes the whole SingleStepTests SPC700 suite (256,000 cases).
- `rc-m68k`'s 68000 engine (`m68000`) is checked against SingleStepTests 68000 (see its `tests/singlestep-expected.md`).
- `rc-v30` passes the SingleStepTests V30 suite, recorded from a real chip: 1,743,883 single instructions and 360,967 with
  the trap flag, INT or NMI active (final state, undefined flags included, and memory; its clocks are a model and are not compared).
- The suites are fetched, never committed: `scripts/fetch_singlesteptests.sh 65816 <folder>` (or `spc700`, `sm83`, `v30`), then
  `RC_SST_65816=<folder> cargo test --release -p rc-w65c816 --test singlestep`.

The FPU and PMMU semantics are `[H?]`: written from documentation, with no reference to compare them with.
`rc-gsu` and `rc-sa1` are what retroclawd's SNES runs: since 0.2.0 its own code, written from Fullsnes and compared with bsnes as a black box. What
the chip draws is equal in 58 Super FX test ROMs once each has finished; a cartridge that shows the SA-1's arithmetic, bit reader, DMA, bitmap view and
character conversions gives the same picture. Neither models bus conflicts with the SNES.

## Speed

`cargo run --release -p cpu-bench` measures every CPU core; numbers, comparing and profiling are in
[`docs/benchmarks.md`](docs/benchmarks.md).

## Use

```toml
[dependencies]
w65c816 = { package = "rc-w65c816", version = "0.1" }
```

```rust
use w65c816::{Bus, Cpu};

struct Ram(Vec<u8>);
impl Bus for Ram {
    fn read(&mut self, a: u32) -> u8 { self.0[a as usize & 0xFFFF] }
    fn write(&mut self, a: u32, v: u8) { self.0[a as usize & 0xFFFF] = v; }
}

let mut ram = Ram(vec![0; 0x10000]);
let mut cpu = Cpu::new();
cpu.reset(&mut ram);
let cycles = cpu.step(&mut ram);        // one instruction; the bus cycles it used
let (text, len) = w65c816::disassemble::disassemble(&ram.0[0x8000..0x8004], 0x8000, false, false);
```

`cargo test --workspace` runs the tests. Licence GPL-3.0-or-later.
