# One 68k core

2026-12-08. Status: written, awaiting the owner's approval.

## Why

Two crates run the 68000 family today. `rc-mc68000` is a 68000 only, follows every bus cycle and is checked against SingleStepTests;
Atari ST, Mega Drive, Mega-CD, Neo Geo and Amiga 500 use it. `rc-m68k` covers 68000 to 68040 with estimated timing; the Amiga 1200 uses it.
Their names do not tell them apart, instruction behaviour is written twice, and `rc-m68k` is slower on the same code (about 43 against
58 million instructions a second on the `mixed` benchmark). The Sharp X68000 comes next and needs a 68000 and, later, a 68030.

The owner wants one core that is fast and accurate, with a choice of compatibility level like Amiberry's.

## Goals

- One crate, `rc-m68k`, for 68000, 68010, 68020, 68030 and 68040, with one bus interface and one disassembler.
- In the end, each instruction written once.
- Accuracy that exists today is kept exactly: the ST, Mega Drive, Mega-CD, Neo Geo and Amiga behave the same after every stage.
- No stage makes a machine more than 3 % slower (measured, see Gates).
- The Sharp X68000 can start after stage 1.

## Not goals

- A JIT (see "Later").
- True cycle exactness for 68020 and up. "Accurate" there stays what the Amiga 1200 has: instruction cache and bus timing.
- The X68000 machine itself, and speed work on video or sound.

## Approaches considered

- **A. One front, two engines.** One name and interface, the two engines inside. Least work and risk; instructions stay written twice.
- **B. One engine, timing as a part that can be swapped.** Written once, each timing level compiles to its own code. Most work.
- **C. Make `rc-m68k` bus exact and delete `rc-mc68000`.** Redoes proven work on the slower base.

**Chosen (owner): B, in stages, with A as stage 1.** The shared engine grows from `rc-mc68000`.

## Compatibility levels

A finding that narrows the earlier proposal: **the CPU is a small part of a machine's time** (A500 3 %, Mega Drive 12 %, A1200 12 %,
Atari ST 7 %), and the bus-exact engine is already the faster one. A cheaper CPU timing level would gain almost nothing by itself. Speed
from a lower level comes from the machine's own shortcuts (video, disk, blitter).

So:

- A level is chosen per machine through the existing `--execution-mode` option; today's `fast` and `accurate` keep their meaning.
- A third level, `compatible`, is added to a machine only when it has a real and measured difference to offer on both sides (the existing
  rule: a family wires a level to real differences before declaring it). No machine gets it as part of this work.
- The shared engine takes its timing as a type parameter, so a cheaper CPU level can be added later without touching instructions. Only the
  levels that have a user are built.

## Stages

Each stage is merged and usable on its own, and gets its own plan. Plan only the next one.

### Stage 1: one crate, one interface

- The `rc-mc68000` source moves into `rc-m68k` as a module with its own `Cpu` type; the present family engine keeps its `Cpu` type beside it.
- One bus trait for both, built on today's `M68kBus`: reads and writes return a bus fault or a value and carry the function code; `sync` for
  internal clocks, `iack`, `reset_devices`. A long size exists for 32-bit models; the 68000 model never issues one. The 68020+ hooks
  (`access_clocks`, `translate`, `breakpoint`, `coprocessor`, `mmu_op040`, `mmu_regs040`) are provided methods with defaults.
- One disassembler. Its text for 68000 instructions must equal today's `rc-mc68000` text for all 65 536 first words (debuggers and
  tools show it); where the two differ today, `rc-mc68000`'s wins.
- `rc-m68881`, `rc-pmmu`, `rc-mmu040` and any tool using either crate move to the new interface.
- `rc-mc68000` gets no further versions; its published versions stay on crates.io.
- retroclawd's machines move to the new crate. Save states made before stage 1 load after it.

### Stage 2: timing as a part

- The 68000 engine is made generic over a timing type; "every bus cycle" is the first and, until a user appears, only one.
- Gate: identical SingleStepTests results and bus transaction lists, no slower.

### Stage 3: 68010 and 68020 in the shared engine

- Instructions, addressing modes, exception frames and the 68020 cache and bus timing move into the shared engine, selected by model.
- The old family engine stays as the reference in tests: random programs, both engines, same registers, memory and clocks.
- The Amiga 1200 moves; its manifest and timing probes give the same results.

### Stage 4: 68030 and 68040

- The rest, with the MMU and FPU hooks; the old family engine is deleted and the two `Cpu` types become one.

## Gates for every stage

- retroclawd-core: all tests, including SingleStepTests (996 322 exact cases as today) and the differential tests.
- retroclawd: `cargo test --workspace --features debug`, the scenario manifests of `atari-st`, `atari-ste`, `atari-mega-st`, `genesis`,
  `segacd`, `neogeo`, `amiga-500` and `amiga-1200`, with no new failure or known gap.
- Speed: the `mc68000` and `m68k` rows of `cpu-bench` against a baseline saved before the stage, and `tools/speed_test.py` for the eight machines above. A loss
  over 3 % that repeats is fixed or brought to the owner.

## Constraints

- retroclawd builds `rc-*` from crates.io. A stage is developed against the local checkout, and its crates are published before the
  retroclawd change can pass CI. Publishing happens only on the owner's word.
- `#![forbid(unsafe_code)]` stays.
- Clean room: reference emulators are black boxes.

## Later: a JIT

Neither core translates code; both interpret. A JIT would help only with a very fast CPU (68040 and up, or "as fast as possible"), cannot
be cycle exact, and means a translator for the whole instruction set on x86-64 and ARM64, handling of self-modifying code and interrupts,
and `unsafe` code. It is not part of this work. Reopen when a 68040 or 68060 machine is wanted and the interpreter measures too slow;
start with a throwaway experiment.

## Left to the builder

Module and type names inside the crate, how the move is split into commits, how the timing type is expressed, version numbers.
