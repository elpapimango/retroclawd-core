# CLAUDE.md

Cargo workspace of 37 library crates under `crates/`, published as `rc-<dir name>` (the `[lib] name` stays the short name so
`use z80::...` works). Consumed by retroclawd and retroclawd-tools. Release order is dependencies first: `rc-machine`, `rc-z80`,
`rc-mos6502`, `rc-v30`, `rc-m68k` (then `rc-m68881`, `rc-pmmu`, `rc-mmu040`), `rc-cbm-dos`, `rc-d64`..., `rc-cpc-snapshot` and the other snapshot crates after `rc-z80`.
A change to a public type is a version bump of that crate and of both consumers.
`rc-mc68000` is no longer developed (last version 0.1.1 on crates.io): its engine is `rc-m68k`'s module `m68000`.
`crates/cpu-bench` (unpublished) measures the CPU cores: before and after a change to one, `cargo run --release -p cpu-bench --
--save` / `--compare` (`docs/benchmarks.md`, which also says how far the numbers can be trusted).
Commits end with `Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>`.
