# CPU benchmarks: design

Status: approved 2026-12-08; part one built (see `docs/benchmarks.md`), profiles waiting for an administrator recording. Plan: `docs/superpowers/plans/2026-12-08-cpu-benchmarks.md`.

## Why

Find where the CPU cores waste host time, and make them faster (owner, 2026-12-08). No core has a benchmark today, so nobody knows how fast any of them is or
whether a change made one slower. The baseline also protects a later merge of `rc-mc68000` and `rc-m68k`.

Whether a faster core makes a *machine* faster is a separate question (on the Amiga, the notes say the chip set loop takes most of the time). So: cores first,
then machines (owner chose "both, cores first").

## Goals

* One command measures all eight CPU cores: `z80`, `mos6502`, `huc6280`, `mc68000`, `m68k`, `w65c816`, `spc700`, `gsu`.
* The same method for all, and a saved baseline to compare against.
* For any core and program, a profile that names the functions where the time goes.
* Then: for retroclawd's slowest machines (Amiga first), the share of host time spent in the CPU.

## Not goals

* Making anything faster. Optimisations are decided afterwards from the numbers, each as its own change.
* A pass/fail speed limit in CI.
* Comparing with other people's emulators.
* Merging the two 68k crates.

## Approaches

* **A, one benchmark program (chosen):** a new unpublished crate in this workspace. One overview, no new dependencies; the repeat-and-summarise code is ours.
* **B, `criterion` in each crate:** proper statistics, but eight copies of the setup, a heavy dependency and no single overview.
* **C, count host instructions (valgrind):** steady enough to gate CI, but Linux only and counts are not time.

## Design

**Crate** `crates/cpu-bench`, package `cpu-bench`, `publish = false`. A binary; it uses the cores by path, through their public `step` and bus traits only.
No core's source changes for the benchmarks.

**Bus:** flat RAM in an array, no wait states, no devices, no tracing. The same code for every core as far as their bus traits allow, so the bus costs the same
everywhere and the number is mostly the core.

**Programs** per core, each an endless loop:

| Program | What it exercises |
|---|---|
| `alu` | register arithmetic and logic |
| `memory` | block copy through the addressing modes the chip uses for it |
| `branch` | taken and not-taken conditional branches |
| `call` | subroutine call, return, push and pop |
| `mixed` | all of the above in proportions like ordinary code |

`gsu` has no stack and stops itself when its GO flag clears; it gets the programs that make sense for it (`call` as link and jump). The programs are bytes in the source with the assembly text
beside them, so a build needs no assembler.

**Variants:** where one core has settings that change its speed, each is its own row. Today: `m68k` as 68000, as 68020, and as 68020 with `timing` on.
`mc68000` and `m68k` as 68000 run byte-identical programs, side by side.

**Measuring** (changed while building, 2026-12-08; the first text said "median"): run a fixed number of instructions after a warm-up run, in fifteen fresh
processes, and report the **fastest** and the spread (fastest to slowest). On the owner's PC the same program ran at half speed in some processes and not
others (host predictor state), so the median of one process changed by up to 45 % between identical runs. One thread. A run of everything takes about a minute.

**Reported per row:** million instructions per second, nanoseconds per instruction, and times real chip speed (emulated clocks per second over the chip's
clock; the clock used is named in the table). A core whose `step` does not return clocks has no such figure.

**Correctness guard:** each program leaves a result that the benchmark checks. A program that has run off into data would otherwise report a wonderful speed.

**Baseline:** `--save` writes the results to a file, `--compare` prints the change against it. Baselines depend on the PC, so they are kept outside git by
default; one reference table, with the PC and compiler named, goes into `docs/benchmarks.md`.

**CI:** builds the crate and runs every program briefly to check the results; speed is not judged.

**Profiling:** a cargo profile `profiling` (release with symbols; the release profile strips them) and a documented command to record one core and program
with `samply` (0.13.1, installed on the owner's PC; on Windows it records through the Windows Performance Toolkit, also installed).

**Part two, machines** (in retroclawd, after part one): record the existing headless runs of the slowest machines with `samply`, and write down for each how
much of the time is in the CPU core, the video, the sound and the rest. Output is a table and a ranked list of candidates to optimise; no code changes.

## Constraints

* The existing crates' public interfaces, published versions and behaviour do not change; nothing is published to crates.io.
* No new dependency in any published crate.
* Pushing and merging need the owner's approval at the time.

## Left to the builder

The programs themselves, the instruction counts and number of repeats, the baseline file's format and the command line beyond `--save` and `--compare`.

## Unknown

Whether `samply` needs administrator rights to record on this PC (not tried; expected). If it does, the owner runs the recording command, or approves the
prompt when it appears.
