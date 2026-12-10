# One 68k core, stage 2: timing as a part. Implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The 68000 engine (`m68k::m68000::Cpu`) takes its clock accounting from a timing type, so a cheaper CPU level can be added later without touching instruction code. The only timing built is the one that exists: every bus cycle.

**Architecture:** `trait Timing` answers three questions the engine already asks in exactly three places (`bus_read`, `bus_write`, `idle` in `m68000/cpu.rs`): clocks of a read cycle, of a write cycle, of an internal interval. `Cpu<T: Timing = BusCycles>` holds a zero-sized `T`. `BusCycles` returns 4, 4 and `n`, so behaviour, bus transactions and speed stay as they are. A test timing that doubles every cost proves the parameter is real.

**Tech Stack:** Rust 2024, `rc-m68k` in retroclawd-core (branch `one-68k-core-stage2`, cut from `main` at the stage 1 merge `4c84e67`).

**Spec:** `docs/superpowers/specs/2026-12-08-one-68k-core-design.md`, "Stage 2: timing as a part". Gate there: identical SingleStepTests results and bus transaction lists, no slower.

## Global Constraints

- `#![forbid(unsafe_code)]` stays.
- SingleStepTests 68000/v1 results identical: the `m68000_singlestep` test asserts exact expected-failure counts; run it with `RC_SST_DIR=C:/Users/matti/Workspace/goldens/sst68000` in release.
- Save states: `tests/state_layout.rs` passes unchanged (`Cpu<T>` serialises exactly as `Cpu` does; the timing field is `#[serde(skip)]`).
- Source compatibility: `m68000::Cpu` in a type position and `Cpu::new()` in an expression keep working in retroclawd's machines unchanged (type parameter default; `new` only on `Cpu<BusCycles>`, as `HashMap::new` is).
- No repeatable loss over 3 % in `cpu-bench` (`mc68000` rows), measured against `baseline/cpu-bench.exe` side by side (`baseline/ab.py`, pinned to one core).
- Version: `rc-m68k` 0.4.1 (additive; `rc-m68881`, `rc-pmmu`, `rc-mmu040` need no change). Publishing and merging only on the owner's word.
- Commits end with `Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>`; `cargo fmt --all` before each; edit CRLF files with newline-preserving scripts.

## Review Focus

- A machine that names the type as `m68000::Cpu` in a struct field or serde derive (Amiga's `Cpu::M68000(m68000::Cpu)`) still compiles and serialises as before.
- `Bus::sync` receives the clocks the timing charged, not the bus-exact count, so devices stay in step with the CPU's clock under any timing.
- The multiply and divide timing in `ops/muldiv.rs` is computed in bus-exact clocks and goes through `idle`, so a timing sees it as internal clocks.
- `step` while stopped or halted (4 clocks) and `reset` (40 clocks, asserted by a unit test) go through the same three questions.
- A timing that returns 0 for an internal interval must not stall `step` (it still returns after the instruction).

## Task 1: Baseline

**Files:** `.superpowers/sdd/2026-12-09-one-68k-core-stage2/baseline/` (git-ignored workspace)

- [ ] **Step 1:** From `main` at `4c84e67`: `RC_SST_DIR=... cargo test --release -p rc-m68k > baseline/tests.txt`. Expected: all pass, `m68000_singlestep` prints 124 groups.
- [ ] **Step 2:** `cargo build --release -p cpu-bench` and copy `target/release/cpu-bench.exe` to `baseline/cpu-bench.exe`. The stage 1 `ab.py` (in `.superpowers/sdd/2026-12-08-one-68k-core-stage1/baseline/`) is the comparison script.
- [ ] **Step 3:** In retroclawd on `master` (stage 1 merged, lock on crates.io `rc-m68k` 0.4.0): `bash tools/build_all.sh --only rcd` and copy `target/release/rcd.exe` to `baseline/rcd.exe`. Save one state per 68000 machine with `states.py make` (stage 1's script) into `baseline/` for the load check.

## Task 2: The timing type

**Files:**
- Create: `crates/m68k/src/m68000/timing.rs`
- Modify: `crates/m68k/src/m68000/{mod.rs,cpu.rs,ea.rs,exception.rs}`, `crates/m68k/src/m68000/ops/*.rs` (every `impl Cpu` block becomes `impl<T: Timing> Cpu<T>`)
- Test: `crates/m68k/tests/m68000_timing.rs`

**Interfaces:**
- Produces: `m68k::m68000::Timing` (public trait), `m68k::m68000::BusCycles` (public unit struct, `Default`), `Cpu<T: Timing = BusCycles>`, `Cpu::<T>::with_timing(timing: T) -> Cpu<T>`, `Cpu::<BusCycles>::new()` unchanged.
- Trait, exactly: `pub trait Timing: Copy + Default + std::fmt::Debug + PartialEq + Eq + 'static { fn read(self, size: Size, instruction: bool) -> u32; fn write(self, size: Size) -> u32; fn idle(self, n: u32) -> u32; }`. `BusCycles`: `read` 4, `write` 4, `idle` returns `n`. Every method is `#[inline(always)]`.

- [ ] **Step 1: Write the failing test** `tests/m68000_timing.rs`. A `Doubled` timing (derive the trait's bounds; `read` and `write` 8, `idle` 2n). A small program on a recording bus: `moveq #5,d0 ; move.l d0,$3000 ; mulu #7,d0 ; add.w $3000,d0 ; bsr.s +2 ; rts ; nop`. Two tests:
  - `a_timing_changes_the_clocks_and_nothing_else`: run `Cpu::new()` and `Cpu::with_timing(Doubled)` over the same program; assert equal registers (`d`, `a`, `pc`, `sr()`), equal memory, equal bus transaction lists (address, size, function code, read or write, in order) and `clocks_doubled == 2 * clocks_exact` per step.
  - `the_bus_is_synced_with_the_clocks_the_timing_charged`: the recording bus sums `sync(n)` plus 4 per cycle it saw as bus-exact; for `Doubled` the sum of `sync(n)` equals `2 *` the sum for `BusCycles` (internal clocks only; bus cycles do not call `sync`).
- [ ] **Step 2: Run it.** `cargo test -p rc-m68k --test m68000_timing`. Expected: FAIL to compile (`Doubled: Timing` not found, `with_timing` missing).
- [ ] **Step 3: Implement `m68000/timing.rs`** with the trait and `BusCycles`; export both from `m68000/mod.rs`. Make `Cpu` generic: add the field `#[serde(skip)] timing: T` (the struct keeps its derives; `T`'s bounds cover them); `impl Cpu<BusCycles> { pub fn new() }` and `impl Default for Cpu<BusCycles>`; `impl<T: Timing> Cpu<T> { pub fn with_timing(timing: T) -> Self }` with the body `new` has today; `bus_read` charges `self.timing.read(size, instruction)`, `bus_write` charges `self.timing.write(size)`, `idle(n)` charges `self.timing.idle(n)` to both `clocks` and `unsynced`. Every other `impl Cpu` block (cpu, ea, exception, ops) takes the parameter; nothing else changes. `Cpu::new()` call sites in `src/m68000/cpu.rs` tests stay as they are.
- [ ] **Step 4: Run the test.** Expected: both PASS.
- [ ] **Step 5: Whole crate, release, with SST.** `RC_SST_DIR=C:/Users/matti/Workspace/goldens/sst68000 cargo test --release --workspace`. Expected: all pass, SST groups and expected-failure counts as in `baseline/tests.txt`; `state_layout` unchanged.
- [ ] **Step 6: Speed.** `cargo build --release -p cpu-bench`; `python baseline/ab.py baseline/cpu-bench.exe target/release/cpu-bench.exe 8` (use full paths). Expected: no repeatable loss over 3 % in the `mc68000` rows; if one shows, re-run with more rounds before acting; a real loss is fixed (usually a missing `#[inline(always)]`) or brought to the owner.
- [ ] **Step 7: Commit** `m68k: the 68000 engine takes its timing as a type`.

## Task 3: Machines, documents, version

**Files:** `crates/m68k/Cargo.toml` (0.4.1), `crates/m68k/src/lib.rs` (crate doc names `Timing`), `CLAUDE.md`, `docs/benchmarks.md` (one line); retroclawd (temporary uncommitted `[patch.crates-io]` only).

- [ ] **Step 1:** Version `rc-m68k` 0.4.1; the crate doc says the 68000 engine's timing is a type parameter and that `BusCycles` is the one timing today.
- [ ] **Step 2:** In retroclawd on a branch from `master`, add the temporary patch to the local `rc-m68k`; build without source changes: `cargo test --workspace --features debug`. Expected: PASS, 2427 tests as before (machines compile unchanged, which is the source-compatibility gate).
- [ ] **Step 3:** Build `rcd`/`rcdd`; load every `baseline/<id>.state` with the new `rcd` and compare the picture with the old one (byte-identical); run the eight manifests (`baseline/scenarios.sh`-style, see stage 1) and `speed_ab.py baseline/rcd.exe target/release/rcd.exe 5`. Expected: states load, pictures identical, manifests as before, no repeatable loss over 3 %.
- [ ] **Step 4: Commit** in retroclawd-core `m68k 0.4.1`; remove the patch in retroclawd (nothing to commit there but the lock after publishing).

## Task 4: Publish and land (stops for the owner)

- [ ] **Step 1:** Report the gate results and ask: push `one-68k-core-stage2` in retroclawd-core, open and merge the PR, publish `rc-m68k` 0.4.1.
- [ ] **Step 2:** After publishing: `cargo update -p rc-m68k` in retroclawd, commit the lock file on a branch, ask to push and merge.
