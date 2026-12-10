# rc-m68k decisions

One line each: decision, reason. Newest last. Stage 3 (2026-12-09) was decided without the owner, who asked for the simplest option that passes the validation ladder, reuse before new code, accuracy before speed.

- Stage 1 (2026-12-08): `rc-mc68000` moves into `rc-m68k` as `m68000`, one `Bus`, one `disassemble`. Reason: the owner's "one crate" with no change to any machine's behaviour (SingleStepTests, states, manifests all identical).
- Stage 2 (2026-12-09): the 68000 engine takes its timing as a type (`Cpu<T: Timing = BusCycles>`). Reason: a cheaper CPU level later without touching instructions; `BusCycles` is the only timing built.
- Stage 3: the 68010-040 instructions are NOT ported into the bus-cycle-exact engine. Reason: SingleStepTests has no 68010/68020 data (the `680x0` repository holds `68000` only), so a port would trade a validated instruction-level engine (the Amiga 1200 manifest and timing probes) for cycle-style code nobody can check; accuracy comes first.
- Stage 3: what is built is `m68k::Processor`, one CPU type with the two engines behind it (`Processor::M68000(m68000::Cpu)`, `Processor::M68k(Box<Cpu>)`) and one set of methods (`pc`, `sr`, `registers`, `set_ipl`, `step`, `reset`). Reason: the Amiga already hand-wrote exactly this enum and the Sharp X68000 (68000, later 68030) needs it; reuse its serde layout so no saved state changes.
- Stage 3: the Amiga uses `Processor`; its own enum goes. Reason: one copy of the glue.
- Stage 3: `Processor::new(model)` gives the exact engine for `Model::M68000` only; every other model, the 68008 included, gets the family engine. Reason: the exact engine is a 68000 with a 16-bit bus.
- Stage 3: the old merge target (one `Cpu` type for all models, instructions written once) stays open as stage 4 and needs a 68020 oracle first (see the owner's blockers in the report): PUAE-probe results exist for the Amiga 1200 only.
