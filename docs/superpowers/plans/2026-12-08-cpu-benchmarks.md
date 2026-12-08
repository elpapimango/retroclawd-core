# CPU Benchmarks Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** One command that measures all eight CPU cores against a saved baseline, a way to profile any of them, and a table of where retroclawd's slowest machines spend their time.

**Architecture:** An unpublished binary crate `crates/cpu-bench` drives each core over flat RAM through its public `step`. Every program proves it is still running correctly, so a runaway one cannot report a speed. Profiling is `samply` plus a small script that sums self time per function.

**Tech Stack:** Rust (workspace of `retroclawd-core`), std only; Python 3 for the profile summary; samply 0.13.1.

**Spec:** `docs/superpowers/specs/2026-12-08-cpu-benchmarks-design.md`

## Global Constraints

- The existing crates' sources, public interfaces, published versions and behaviour do not change; nothing is published to crates.io.
- `cpu-bench` has `publish = false` and no dependency outside this workspace.
- One thread. A run of everything takes about a minute.
- Pushing and merging need the owner's explicit approval at the time.
- Work on branch `cpu-bench` (retroclawd-core) and, for Task 7, `machine-profiles` (retroclawd).
- `cargo fmt --all` and `cargo clippy -p cpu-bench --all-targets -- -D warnings` before every commit; `git add` explicit paths; commits end with the attribution line the session gives.

## Review Focus

- A program that runs off into data or halts the CPU: the run must fail with the core and program named, never print a speed.
- A baseline file that is missing, malformed, or from an older run with different rows: a plain message; unmatched rows are shown as new, not as 0 %.
- A debug build: the tool must say the numbers are meaningless there (and `--save` must refuse).
- `--only` that matches nothing: say so and exit non-zero.
- The compiler removing the work: the run loop's result (clocks and probe) must be used, and the numbers must be plausible against each other.

---

### Task 1: Harness and the 6502

**Files:**
- Create: `crates/cpu-bench/{Cargo.toml,src/lib.rs,src/measure.rs,src/main.rs,src/cores/mod.rs,src/cores/mos6502.rs}`
- Test: `crates/cpu-bench/tests/programs.rs`

**Interfaces (produced, used by Tasks 2-5):**

```rust
pub const PROGRAMS: [&str; 5] = ["alu", "memory", "branch", "call", "mixed"];

/// What a program shows about itself after running.
pub struct Probe { pub pc: u32, pub passes: u32, pub result: u32 }

pub trait Subject {
    /// Runs `n` instructions; returns the emulated clocks they took (0 for a core that does not count them).
    fn run(&mut self, n: u64) -> u64;
    fn probe(&self) -> Probe;
}

pub struct Case {
    pub core: &'static str,
    pub variant: &'static str,          // "" when a core has one
    pub program: &'static str,          // one of PROGRAMS
    pub clock_hz: Option<u64>,          // None: no times-real-chip figure
    pub code: std::ops::Range<u32>,     // where the PC may be
    pub expected: u32,                  // the result each pass leaves
    pub make: fn() -> Box<dyn Subject>,
}

pub fn cases() -> Vec<Case>;
/// Err names the core, variant, program and what was wrong (pc, passes or result).
pub fn check(case: &Case, probe: &Probe) -> Result<(), String>;

pub struct Sample { pub mips: f64, pub ns: f64, pub times_real: Option<f64>, pub spread_percent: f64 }
pub fn measure(case: &Case, instructions: u64, repeats: usize) -> Result<Sample, String>;
pub fn median_and_spread(values: &mut [f64]) -> (f64, f64); // spread: (max - min) / median * 100
```

The step loop lives inside each core's `Subject::run` (monomorphized); `dyn` is crossed once per run, never per instruction.

**Program contract, all cores:** an endless loop; at the end of each pass it adds one to a pass counter in RAM and stores the pass's result in RAM. What each does:
`alu` register arithmetic and logic on constants; `memory` copy 256 bytes and sum the copy; `branch` a counted loop with a condition taken every other time, result the number taken; `call` calls nested three deep with a push and pop in each, result built by the callees; `mixed` the four bodies' work in one pass. Bytes in the source, assembly text beside them. Check them with `rcasm`/`rcdis` (`../retroclawd-tools/target/release/`) where it supports the CPU.

- [ ] **Step 1: Failing tests** in `tests/programs.rs`:

```rust
#[test]
fn every_case_runs_its_program() {
    for case in cpu_bench::cases() {
        let mut s = (case.make)();
        s.run(200_000);
        cpu_bench::check(&case, &s.probe()).unwrap();
    }
}
#[test]
fn every_core_has_all_five_programs() { /* group cases by (core, variant); each set == PROGRAMS, except where Task 4 says */ }
#[test]
fn a_program_that_has_left_its_code_fails_the_check() {
    // a Probe with pc outside `code`, one with passes 0, one with the wrong result: each Err, naming core and program
}
```

and in `measure.rs`: `median_and_spread(&mut [4.0, 2.0, 3.0]) == (3.0, 66.66..)`.
- [ ] **Step 2:** `cargo test -p cpu-bench`. Expected: FAIL (does not compile).
- [ ] **Step 3: Implement** the harness and `cores/mos6502.rs` (flat 64 KiB, `clock_hz = 985_248`). `main.rs` prints one line per case for now; defaults 5 repeats after one warm-up, the instruction count chosen so one repeat takes about 0.15 s.
- [ ] **Step 4:** `cargo test -p cpu-bench` passes; `cargo run --release -p cpu-bench` prints five `mos6502` rows.
- [ ] **Step 5: Commit** `cpu-bench: harness and the 6502`.

### Task 2: Z80, HuC6280, SPC700, 65C816

**Files:** `src/cores/{z80.rs,huc6280.rs,spc700.rs,w65c816.rs}`, `src/cores/mod.rs`, `Cargo.toml`

**Interfaces:** consumes Task 1's. Clocks: z80 `4_000_000`; huc6280 `7_159_090` with `fast = true` and `mpr[i] = i`; spc700 `1_024_000`; w65c816 `3_579_545` (native mode, 16-bit registers in `alu` and `memory`). Z80 `memory` uses `LDIR`; 65C816 uses `MVN`.

- [ ] **Step 1:** Add the four to `cases()` as empty entries. `cargo test -p cpu-bench`. Expected: FAIL in `every_case_runs_its_program`.
- [ ] **Step 2: Implement** the four modules. The `z80` bus is `machine::Bus` with only `read` and `write` written.
- [ ] **Step 3:** Tests pass; the release run shows 25 rows.
- [ ] **Step 4: Commit** `cpu-bench: Z80, HuC6280, SPC700 and 65C816`.

### Task 3: The two 68k cores

**Files:** `src/cores/m68000.rs` (both crates), `tests/programs.rs`

**Interfaces:** rows `mc68000`/"" (`clock_hz 7_093_790`), `m68k`/"68000" (`None`: its clocks are estimates), `m68k`/"68020" (`None`), `m68k`/"68020 timing" (`Some(14_187_580)`, `timing = true`, `cacr = 1`, the default `access_clocks`). One set of program bytes, started through `reset` (vectors at 0 and 4), 1 MiB RAM.

- [ ] **Step 1: Failing test** `the_68000_rows_run_identical_code`: after 200 000 instructions `mc68000` and `m68k`/"68000" give equal `Probe { pc, passes, result }` for every program.
- [ ] **Step 2:** Run. Expected: FAIL (no such cases).
- [ ] **Step 3: Implement.** A difference between the two cores here is a finding: report it, do not bend the program around it silently.
- [ ] **Step 4:** Tests pass. **Commit** `cpu-bench: the two 68k cores`.

### Task 4: GSU

**Files:** `src/cores/gsu.rs`

**Interfaces:** `clock_hz: None`, `run` returns 0. Code at `pbr = 0`, `r[15]` set and `start` called; loops never execute `STOP`. `call` is `LINK` and `JMP`. `memory` goes through the RAM instructions.

- [ ] **Step 1:** Add the `gsu` cases. Run. Expected: FAIL.
- [ ] **Step 2: Implement.** If a program of the five makes no sense on this chip, leave it out, list it in `every_core_has_all_five_programs` with the reason.
- [ ] **Step 3:** Tests pass. **Commit** `cpu-bench: the Super FX`.

### Task 5: Command line, table and baseline

**Files:** `src/baseline.rs`, `src/main.rs`; Test: in `baseline.rs`

**Interfaces:**

```rust
pub type Rows = std::collections::BTreeMap<(String, String, String), f64>; // (core, variant, program) -> mips
pub fn save(path: &Path, rows: &Rows) -> std::io::Result<()>;  // one tab-separated line per row
pub fn load(path: &Path) -> Result<Rows, String>;               // Err names the file and the bad line
pub fn change_percent(old: f64, new: f64) -> f64;
```

Command line: `cpu-bench [--only SUBSTRING] [--quick] [--save [FILE]] [--compare [FILE]]`; FILE defaults to `target/cpu-bench/baseline.tsv`. `--only` matches `core/variant/program`. `--quick`: one repeat, a tenth of the instructions. Columns: core, variant, program, MIPS, ns/instr, x real (or `-`), spread %, and with `--compare` the change (`new` for a row the file lacks). A debug build prints a warning and refuses `--save`.

- [ ] **Step 1: Failing tests:** `a_saved_baseline_loads_back` (round trip), `a_bad_line_is_named`, `change_is_in_percent` (`change_percent(100.0, 110.0) == 10.0`).
- [ ] **Step 2:** Run. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4:** Tests pass; by hand: `--save`, then `--compare` (changes within a few percent), `--only nothing` exits non-zero with a message, `--compare missing.tsv` says which file.
- [ ] **Step 5: Commit** `cpu-bench: command line and baseline`.

### Task 6: Profiling and the reference table

**Files:** root `Cargo.toml`, `tools/profile_summary.py`, `docs/benchmarks.md`, `CLAUDE.md`, `README.md`, the spec's Status line

**Interfaces:** `profile_summary.py PROFILE.json.gz [--top 25]` reads a samply profile and its `.syms.json` sidecar and prints self time per function as percentages, library name beside it. Task 7 uses it.

- [ ] **Step 1:** Add `[profile.profiling]` (`inherits = "release"`, `strip = false`, `debug = true`).
- [ ] **Step 2:** Build with `--profile profiling` and record one case: `samply record --save-only --unstable-presymbolicate -o target/cpu-bench/z80.json.gz target/profiling/cpu-bench --only z80//mixed`. Expected: a profile and a sidecar. If Windows refuses for lack of administrator rights, ask the owner to run that command and go on with the file.
- [ ] **Step 3: Write the summary script** against that real file. Expected: the top rows are functions of the `z80` crate or its bus.
- [ ] **Step 4:** Run all of `cpu-bench` in release twice; rows differing by more than 5 % get a longer repeat or are noted. Record the table in `docs/benchmarks.md` with the PC, compiler and date, then the commands for measure, compare and profile.
- [ ] **Step 5: Commit** `cpu-bench: profiling and the first reference table`.

### Task 7: Where the machines spend their time (retroclawd, branch `machine-profiles`)

**Files:** `docs/performance-profile.md` in retroclawd; no code changes

- [ ] **Step 1:** Pick the slowest machines from `machines/*/docs/benchmarks.md` and a headless run of each: at least `amiga-500` and `amiga-1200` (the probe example), the Atari ST in accurate mode and the Mega Drive (`rcd ... --headless --frames N`).
- [ ] **Step 2:** Build with symbols without committing a profile change (`CARGO_PROFILE_RELEASE_DEBUG=true CARGO_PROFILE_RELEASE_STRIP=false`), record each with samply, summarise with Task 6's script.
- [ ] **Step 3:** Write per machine the shares of CPU core, video, sound, bus and the rest (functions grouped by crate and module), with the command used, and a ranked list of candidates to optimise. Each share must sum to about 100 %; name what could not be attributed.
- [ ] **Step 4: Commit** `docs: where the machines spend their time`.
