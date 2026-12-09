# One 68k core, stage 1: one crate, one interface

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `rc-m68k` holds both 68k engines behind one bus trait and one disassembler entry, and retroclawd's machines use only it.

**Architecture:** The `rc-mc68000` source moves into `rc-m68k` as module `m68000`, unchanged in behaviour. Both engines then speak one `Bus` trait.
No instruction is rewritten in this stage; both `Cpu` structs keep their fields, so save states stay readable.

**Tech Stack:** Rust 2024, cargo workspaces `retroclawd-core` (the crates) and `retroclawd` (the machines).

**Spec:** `docs/superpowers/specs/2026-12-08-one-68k-core-design.md`

## Global Constraints

- Behaviour is identical: SingleStepTests 68000 results and bus transaction lists as in the baseline of Task 1; no new manifest failure or known gap.
- No machine or benchmark row loses more than 3 % speed in a repeatable way (pin to one core, compare several runs; this computer is noisy).
- `#![forbid(unsafe_code)]` stays.
- Push, merge and publishing to crates.io only on the owner's word (Task 7).
- Do not touch `retroclawd-tools`' checked-out branch `rcb-pcecd`.
- Never commit test data, ROMs, ADFs, goldens or save states.
- `cargo fmt --all` before each commit; commits end with `Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>`.
- Core work is on branch `one-68k-core` of retroclawd-core; machine work on a branch of the same name in retroclawd, cut from `master`.

## Review Focus

1. A save state made by the old build, loaded by the new one: it loads and runs on to the same picture (Tasks 1 and 6).
2. A bus that refuses a read or write under the 68020+ engine: vector 2 is taken, no panic (Task 3).
3. The 68000 engine never asks a machine for a long access: a machine's `Size::Long` arm may be `unreachable!` (Task 3).
4. A1200 longword accesses at `addr & 2 != 0` and to chip memory: same clocks and bytes as before (Task 6, existing timing tests).
5. Debuggers and `rcasm` listings: 68000 disassembly text is the same for every first word (Task 4).

---

### Task 1: Baseline

Everything later is compared with this. Write results to `<workspace>/baseline/` (the plan's workspace folder, git-ignored).

**Files:** none in either repository.

- [ ] **Step 1:** Fetch SingleStepTests `68000/v1` into `C:/Users/matti/Workspace/goldens/sst68000` using the 68000 branch of
  `retroclawd/shared/scripts/fetch_singlesteptests.sh` (read the script first).
- [ ] **Step 2:** `RC_SST_DIR=... cargo test --release -p rc-mc68000 -p rc-m68k` in retroclawd-core; save the output.
  Expected: all pass, no "SingleStepTests not fetched" line.
- [ ] **Step 3:** `cargo run --release -p cpu-bench -- --only mc68000 --save <workspace>/baseline/mc68000.tsv`, and the same with `--only m68k` to `m68k.tsv`.
- [ ] **Step 4:** In retroclawd at `master` (after PR #41): `cargo build --release -p retroclawd --bin rcd`; copy to `baseline/rcd.exe`.
- [ ] **Step 5:** With `baseline/rcd.exe`, for `atari-st`, `atari-ste`, `genesis`, `segacd`, `neogeo`, `amiga-500`, `amiga-1200` (arguments as in
  `tools/speed_test.py`): `--headless --frames 300 --dump-state baseline/<id>.state`, then `--headless --load-state baseline/<id>.state --frames 100
  --dump-screen baseline/<id>.after.png`. Expected: both runs succeed for all seven.
- [ ] **Step 6:** Build `rcdd` (`tools/build_all.sh`) and run the eight scenario manifests of the spec's Gates; save each summary line.
  Run `python tools/speed_test.py --only <id>` for the same eight; save the numbers.

### Task 2: Move the 68000 engine into rc-m68k

**Files (retroclawd-core):**
- Move: `crates/mc68000/src/*` to `crates/m68k/src/m68000/` (`lib.rs` becomes `mod.rs`), `crates/mc68000/tests/*` to `crates/m68k/tests/`
  (prefix `m68000_`, `differential.rs` as `m68000_differential.rs`, `singlestep-expected.md` unchanged), SST folder path in `.gitignore`
- Delete: `crates/mc68000/`
- Modify: `crates/m68k/{Cargo.toml,src/lib.rs,tests/differential.rs}`, `crates/cpu-bench/{Cargo.toml,src/cores/m68000.rs}`
- Test: `crates/m68k/tests/state_layout.rs`

**Interfaces:**
- Produces: `m68k::m68000::{Cpu, RunState, ExceptionRecord, FaultInfo, BusFault, FunctionCode, IackResponse, M68kBus, Size, disassemble, opcodes}`,
  the same items `mc68000` exports today.

- [ ] **Step 1: Pin the state layout before moving.** In `crates/mc68000/tests/`, print `serde_json::to_string(&Cpu::new())`, then write
  `state_layout.rs` asserting that exact string (`the_68000_cpu_serializes_as_before`) and the same for `m68k::Cpu::new(Model::M68020)`
  (`the_68020_cpu_serializes_as_before`). Run: `cargo test -p rc-mc68000 -p rc-m68k state_layout`. Expected: PASS (it pins today's layout).
- [ ] **Step 2:** Move the files; in the moved modules replace `crate::` paths by `crate::m68000::`. The external oracle dev-dependency becomes
  `m68k_oracle = { package = "m68k", version = "=0.14.6" }` (its name collides with ours); `flate2` moves over too.
- [ ] **Step 3:** Tests and `cpu-bench` import `m68k::m68000`. `state_layout.rs` now imports from there, string unchanged.
- [ ] **Step 4:** `RC_SST_DIR=... cargo test --release -p rc-m68k && cargo test --workspace`. Expected: PASS; SingleStepTests counts equal the baseline's.
- [ ] **Step 5: Commit** `m68k: the 68000 engine of rc-mc68000 moves in as module m68000`.

### Task 3: One bus trait

**Files:**
- Create: `crates/m68k/src/bus.rs`
- Modify: `crates/m68k/src/{lib.rs,cpu.rs,ea.rs,exec.rs,timing.rs,disassemble.rs}`, `crates/m68k/src/m68000/*`, `crates/{m68881,pmmu,mmu040}/src/lib.rs`
  and their tests, `crates/cpu-bench/src/cores/m68000.rs`, all `crates/m68k/tests/*.rs`
- Test: `crates/m68k/tests/one_bus.rs`

**Interfaces:**
- Produces, exported at the crate root and used by both engines (`m68000::{M68kBus, Size, ...}` are removed):

```rust
pub enum Size { Byte, Word, Long }            // bytes(), mask(), msb()
pub struct FunctionCode(pub u8);              // today's associated constants and is_supervisor()
pub struct BusFault;
pub enum IackResponse { Vector(u8), Autovector, Spurious }
pub trait Bus {
    fn read(&mut self, addr: u32, size: Size, fc: FunctionCode) -> Result<u32, BusFault>;
    fn write(&mut self, addr: u32, size: Size, value: u32, fc: FunctionCode) -> Result<(), BusFault>;
    fn iack(&mut self, level: u8) -> IackResponse { IackResponse::Autovector }
    fn sync(&mut self, _internal_clocks: u32) {}
    fn reset_devices(&mut self) {}
    fn access_clocks(&mut self, _addr: u32, _size: Size, _write: bool, _elapsed: u32) -> u32 { 4 }
    fn breakpoint(&mut self, _number: u8) -> Option<u16> { None }
    fn coprocessor(&mut self, _cpu: &mut Cpu, _id: u8, _opcode: u16) -> CoprocessorResult { CoprocessorResult::NotPresent }
    fn translate(&mut self, addr: u32, _fc: FunctionCode, _write: bool) -> Result<u32, BusFault> { Ok(addr) }
    fn mmu_op040(&mut self, _cpu: &mut Cpu, _op: u16) {}
    fn mmu_regs040(&mut self, _regs: &Regs040) {}
}
```

`Cpu` in the hooks is the 68020+ engine's. `Size::B/W/L` and `Iack` are renamed away. The doc comments of both old traits are kept.

- [ ] **Step 1: Write the failing tests** in `one_bus.rs`:
  - `one_bus_type_drives_both_engines`: one `Ram: m68k::Bus`; the same short program (`MOVEQ #5,D0`, `ADDQ.L #1,D0`) leaves `d[0] == 6` in
    `m68k::m68000::Cpu` and in `m68k::Cpu::new(Model::M68020)`.
  - `the_68000_engine_never_asks_for_a_long`: a bus whose `read`/`write` panic on `Size::Long` runs `MOVE.L (A0),(A1)` and `MOVEM.L` on the 68000 engine.
  - `a_refused_read_is_a_bus_error_on_the_68020`: `read` returns `Err(BusFault)` at `$100000`; after `MOVE.W $100000,D0` the PC is the vector 2 handler's.
    The same for a refused write.
- [ ] **Step 2:** Run `cargo test -p rc-m68k --test one_bus`. Expected: compile error, `m68k::Bus` has other signatures.
- [ ] **Step 3:** Write `bus.rs`; move both engines to it. The 68020+ engine treats `Err` from `read`/`write` like a refused `translate`
  (`Exc::BusError` with the logical address). Move the coprocessor crates, benchmark and tests over.
- [ ] **Step 4:** `RC_SST_DIR=... cargo test --release -p rc-m68k && cargo test --workspace`. Expected: PASS, SingleStepTests as baseline.
- [ ] **Step 5:** `cargo run --release -p cpu-bench -- --only m68k --compare <workspace>/baseline/m68k.tsv` and the `mc68000` rows against theirs.
  Expected: no row more than 3 % slower in a repeated run; otherwise find the cause before going on.
- [ ] **Step 6: Commit** `m68k: one bus trait for both engines`.

### Task 4: One disassembler entry

**Files:**
- Modify: `crates/m68k/src/disassemble.rs`, `crates/m68k/src/m68000/mod.rs`
- Test: `crates/m68k/tests/disassemble_68000.rs`

**Interfaces:**
- Produces: `m68k::disassemble::disassemble(bytes: &[u8], pc: u32, model: Model) -> (String, usize)` is the only public one;
  for `M68000` and `M68008` its text and length are the old `rc-mc68000` ones. `m68000::disassemble` becomes crate-private.

- [ ] **Step 1:** While `m68000::disassemble` is still public, compute an FNV-1a digest over the text and length of all 65 536 first words, each
  followed by the extension words `$1234 $5678 $9ABC $DEF0`, at `pc = 0x1000`.
- [ ] **Step 2: Write the failing test** `every_68000_word_reads_as_it_did`: the same loop through
  `disassemble(.., Model::M68000)` and `Model::M68008` equals that digest. Run it. Expected: FAIL (the family table words some instructions differently).
  If it passes, keep it and skip the routing.
- [ ] **Step 3:** Route the two models to the 68000 table; make `m68000::disassemble` private.
- [ ] **Step 4:** `cargo test --workspace`. Expected: PASS.
- [ ] **Step 5: Commit** `m68k: one disassembler entry, the 68000 text unchanged`.

### Task 5: Versions and documents

**Files:** `crates/{m68k,m68881,pmmu,mmu040}/Cargo.toml`, `crates/m68k/src/lib.rs` (crate doc), `README.md`, `CLAUDE.md`, `docs/benchmarks.md`

- [ ] **Step 1:** `rc-m68k` 0.4.0; `rc-m68881` and `rc-pmmu` 0.4.0; `rc-mmu040` 0.3.0; their `rc-m68k` requirement `0.4`.
- [ ] **Step 2:** The documents name `rc-m68k` with its two engines; `rc-mc68000` is "no longer developed, last version 0.1.1".
- [ ] **Step 3:** `cargo test --workspace && cargo publish --dry-run -p rc-m68k`. Expected: PASS and a packaged crate; nothing is uploaded.
- [ ] **Step 4: Commit** `m68k 0.4.0`.

### Task 6: retroclawd's machines move

**Files (retroclawd, branch `one-68k-core`):**
- Modify: the `Cargo.toml` of `atari-st`, `atari-st-family`, `genesis`, `segacd`, `neogeo`, `amiga` (and its `fuzz`), `sega-family` if it names the
  crate; every file `grep -rlE "mc68000|m68k::"` finds under `machines/`; `CLAUDE.md` where it names `mc68000`
- Temporary, never committed: `[patch.crates-io] rc-m68k = { path = "../retroclawd-core/crates/m68k" }` in the root `Cargo.toml`

**Interfaces:**
- Consumes: Task 3's `Bus`, `Size`, `FunctionCode`, `BusFault`, `IackResponse`; `m68k::m68000::Cpu`; Task 4's `disassemble`.

- [ ] **Step 1:** Add the patch and replace the dependency by `m68k = { package = "rc-m68k", version = "0.4" }`.
- [ ] **Step 2:** Move each machine's bus to `m68k::Bus`. A 68000-only machine's `match size` gets
  `Size::Long => unreachable!("the 68000 has a 16-bit bus")`.
- [ ] **Step 3:** The Amiga has one `impl m68k::Bus`: `read`/`write` split `Size::Long` into two words exactly as its second impl does today;
  `access_clocks` moves into it; its machine-level `Cpu` enum keeps both variants.
- [ ] **Step 4:** `cargo test --workspace --features debug`. Expected: PASS, the same count as before or more.
- [ ] **Step 5:** Build `rcd` and `rcdd`; load every `baseline/<id>.state` with the new `rcd` (`--load-state ... --frames 100 --dump-screen`).
  Expected: loads, and each picture is byte-identical to `baseline/<id>.after.png`.
- [ ] **Step 6:** Run the eight manifests and `tools/speed_test.py` for the eight machines. Expected: the baseline's results; no repeatable loss over 3 %.
- [ ] **Step 7: Commit** (without the patch lines and without `Cargo.lock`'s path entry) `68k machines use rc-m68k 0.4`.

### Task 7: Publish and land (stops for the owner)

- [ ] **Step 1:** Report the gate results and ask: push `one-68k-core` in retroclawd-core, open and merge the PR, publish `rc-m68k`, `rc-m68881`,
  `rc-pmmu`, `rc-mmu040` in that order.
- [ ] **Step 2:** After they are published: remove the patch, `cargo update -p rc-m68k`, commit the lock file, ask to push and merge retroclawd.
- [ ] **Step 3:** `retroclawd-tools` (`rcasm`, `rcdis`) still pin the old versions and keep building. Offer their move as a small change on a branch
  from its main branch.
