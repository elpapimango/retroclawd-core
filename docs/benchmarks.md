# CPU benchmarks

`crates/cpu-bench` (not published) runs every CPU core over flat RAM through its public `step`, five programs each
(`alu`, `memory`, `branch`, `call`, `mixed`). A program that leaves its code or computes the wrong result fails the run.

```
cargo run --release -p cpu-bench                      # everything, about 50 s
cargo run --release -p cpu-bench -- --save            # keep the numbers (target/cpu-bench/baseline.tsv)
cargo run --release -p cpu-bench -- --compare         # the change against them
cargo run --release -p cpu-bench -- --only m68k/68020 # rows whose core/variant/program holds the text
```

`--quick` measures once instead of in fifteen processes: only to see that things run.

## Reading the numbers

* Each row is the **fastest of fifteen fresh processes**. On this PC the same program can run at half speed in one process
  and full speed in the next (the host's predictors), and anything else running only slows a row. `spread` is slowest to
  fastest.
* Close other programs before measuring. Between two full runs of unchanged code, with a web browser running, 38 of 50 rows
  agreed within 5 %; the rest moved by up to 41 %, nearly all small 8-bit loops (6502 `alu`, `call`, `mixed`; HuC6280
  `memory`). So: believe a change of 10 % or more only if it shows again in a second `--compare`, and in more than one
  program of that core.
* `x real` is emulated clocks against the real chip's clock: Z80 4 MHz, 6502 0.985 MHz, HuC6280 7.16 MHz, SPC700
  1.024 MHz, 65C816 3.58 MHz, GSU 21.48 MHz, V30 8 MHz, 68000 7.09 MHz, 68020 14.19 MHz. `-` where the core counts no clocks or only estimates them.

## Profiling

Build with symbols, then record with [samply](https://github.com/mstange/samply) from an **administrator** terminal (Windows
requires it):

```
cargo build --profile profiling -p cpu-bench
samply record --save-only --unstable-presymbolicate -o target/cpu-bench/z80.json.gz -- target/profiling/cpu-bench --only z80//mixed
python tools/profile_summary.py target/cpu-bench/z80.json.gz      # no administrator needed
```

The summary reads the names from the program's PDB (samply's own come out as `fun_1234`), so do not rebuild between the two.
`samply load FILE` shows the same recording in a browser, without names for the same reason.

### Where three cores spend their time (`mixed`, 2026-12-08)

The `mc68000` rows are `rc-m68k`'s bus-cycle-exact engine (`m68000`), a crate of its own when these were measured.

| Row | In the core | Largest parts |
|---|---|---|
| `z80//mixed` | 75 % | `step` 26 %, `ldir` 9 %, `alu_a_r` 7 %, `reg_get` 4 %, `ld_r_r` 4 %, `refresh` 3 % |
| `mc68000//mixed` | 61 % | `read_loc` 11 %, `step` 10 %, `op_arith_q` 5 %, `OpPattern::matches` 4 %, `idle` 4 % |
| `m68k/68020 timing/mixed` | 76 % | `execute` 10 %, `fetch_word` 9 %, `step` 8 %, `charge_fetch` 5 %, `timing::execution_clocks` 5 %, `timed` and `finish_timing` 3 % each |

The rest is Windows (starting the fifteen processes) and the benchmark's own loop and RAM.

## Reference table

2026-12-08, AMD Ryzen 9 5900HX, Windows 11, rustc 1.100.0, web browser running.
The `v30` rows are of 2026-12-29, the `sm83` rows of 2026-12-31. The `gsu` rows are of 2026-12-24: 0.2.0 counts clocks and has the code cache, which 0.1.0 (150 to 170 MIPS) did not.

```
core     variant       program     MIPS  ns/instr   x real   spread
z80                    alu        146.9      6.81    282.3    45.4%
z80                    memory     117.7      8.49    344.9    26.6%
z80                    branch     141.6      7.06    279.5    50.0%
z80                    call       198.0      5.05    530.3    51.7%
z80                    mixed      128.7      7.77    318.9    37.9%
mos6502                alu        185.4      5.39    447.0   147.3%
mos6502                memory     136.0      7.35    431.3    69.8%
mos6502                branch     162.5      6.15    368.3    37.0%
mos6502                call       185.3      5.40    695.2    95.3%
mos6502                mixed      119.0      8.40    335.9    34.1%
huc6280                alu        204.1      4.90     74.8    52.5%
huc6280                memory     111.1      9.00     73.8    43.8%
huc6280                branch     224.3      4.46     77.2    41.1%
huc6280                call       227.4      4.40    131.2    61.2%
huc6280                mixed      145.0      6.89     70.3    33.2%
sm83                   alu        146.9      6.81    297.8     8.7%
sm83                   memory     198.4      5.04    379.1    13.8%
sm83                   branch     170.9      5.85    283.2    20.2%
sm83                   call       150.9      6.63    507.1    25.6%
sm83                   mixed      190.0      5.26    342.2    16.1%
spc700                 alu        188.0      5.32    447.6    45.5%
spc700                 memory     200.0      5.00    731.8    50.5%
spc700                 branch     211.1      4.74    507.9    59.8%
spc700                 call       193.4      5.17    755.5    47.4%
spc700                 mixed      205.8      4.86    652.6    60.2%
w65c816                alu        126.4      7.91    101.5    57.7%
w65c816                memory     144.1      6.94    160.8    59.6%
w65c816                branch     151.6      6.60    107.7    55.7%
w65c816                call       138.9      7.20    165.3    50.6%
w65c816                mixed      146.8      6.81    130.9    60.6%
m68k     68000         alu         31.2     32.07        -    45.8%
m68k     68000         memory      37.2     26.87        -    38.1%
m68k     68000         branch      46.3     21.60        -    46.8%
m68k     68000         call        32.4     30.83        -    43.2%
m68k     68000         mixed       43.4     23.02        -    48.7%
m68k     68020         alu         32.6     30.71        -    49.9%
m68k     68020         memory      38.9     25.70        -    39.7%
m68k     68020         branch      48.4     20.68        -    44.6%
m68k     68020         call        32.9     30.39        -    42.9%
m68k     68020         mixed       43.9     22.76        -    56.8%
m68k     68020 timing  alu         29.0     34.52      5.0    65.9%
m68k     68020 timing  memory      32.8     30.48     10.0    56.4%
m68k     68020 timing  branch      41.3     24.20      5.8    72.8%
m68k     68020 timing  call        30.1     33.24      7.8    53.0%
m68k     68020 timing  mixed       37.5     26.70      6.9    53.1%
mc68000                alu         41.7     23.95     60.5    46.9%
mc68000                memory      64.7     15.45    100.4    51.9%
mc68000                branch      55.5     18.02     61.3    41.3%
mc68000                call        42.7     23.44     77.9    39.1%
mc68000                mixed       58.3     17.14     71.6    51.4%
gsu                    alu         80.1     12.49     31.3    87.2%
gsu                    memory      84.6     11.82     25.4    87.3%
gsu                    branch      90.7     11.02     24.4    74.7%
gsu                    call        82.2     12.16     26.2    79.6%
gsu                    mixed       91.4     10.94     25.9    67.4%
v30                    alu         55.3     18.08     51.6    42.6%
v30                    memory      49.3     20.27     60.2    39.7%
v30                    branch      61.0     16.38     49.4    21.0%
v30                    call        63.9     15.64     98.7    28.2%
v30                    mixed       56.0     17.85     53.1    30.5%
```
