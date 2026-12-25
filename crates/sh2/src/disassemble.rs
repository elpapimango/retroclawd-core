//! A disassembler for the SH-2, in Hitachi's syntax with `$` for hexadecimal: `mov.l @($10,r5),r6`, `add #-4,r15`,
//! `bt/s $06000120`. Accesses relative to PC show the address they reach: `mov.l @($06000200,pc),r1`.

fn reg(n: u16) -> String {
    format!("r{}", n & 15)
}

/// The mnemonic without operands, or with ones that need no address.
fn text(op: u16, pc: u32) -> Option<String> {
    let (n, m) = (reg(op >> 8), reg(op >> 4));
    let two = |s: &str| Some(format!("{s} {m},{n}"));
    let one = |s: &str| Some(format!("{s} {n}"));
    let size = |i: u16| ["b", "w", "l"][usize::from(i & 3)];
    let byte = op & 0xFF;
    let simm = byte as i8;
    let next = pc.wrapping_add(4);
    Some(match op >> 12 {
        0x0 => match op & 15 {
            0x2 if op >> 4 & 15 < 3 => {
                format!(
                    "stc {},{n}",
                    ["sr", "gbr", "vbr"][usize::from(op >> 4 & 15)]
                )
            }
            0x3 if op & 0xF0 == 0x00 => format!("bsrf {n}"),
            0x3 if op & 0xF0 == 0x20 => format!("braf {n}"),
            i @ 4..=6 => format!("mov.{} {m},@(r0,{n})", size(i)),
            0x7 => return two("mul.l"),
            0x9 if op & 0xF0 == 0x20 => return one("movt"),
            0xA if op >> 4 & 15 < 3 => {
                format!(
                    "sts {},{n}",
                    ["mach", "macl", "pr"][usize::from(op >> 4 & 15)]
                )
            }
            i @ 0xC..=0xE => format!("mov.{} @(r0,{m}),{n}", size(i)),
            0xF => format!("mac.l @{m}+,@{n}+"),
            _ => match op {
                0x0008 => "clrt",
                0x0018 => "sett",
                0x0028 => "clrmac",
                0x0009 => "nop",
                0x0019 => "div0u",
                0x000B => "rts",
                0x001B => "sleep",
                0x002B => "rte",
                _ => return None,
            }
            .into(),
        },
        0x1 => format!("mov.l {m},@(${:x},{n})", (op & 15) * 4),
        0x2 => match op & 15 {
            i @ 0..=2 => format!("mov.{} {m},@{n}", size(i)),
            i @ 4..=6 => format!("mov.{} {m},@-{n}", size(i)),
            i => {
                return two(match i {
                    0x7 => "div0s",
                    0x8 => "tst",
                    0x9 => "and",
                    0xA => "xor",
                    0xB => "or",
                    0xC => "cmp/str",
                    0xD => "xtrct",
                    0xE => "mulu.w",
                    0xF => "muls.w",
                    _ => return None,
                });
            }
        },
        0x3 => {
            return two(match op & 15 {
                0x0 => "cmp/eq",
                0x2 => "cmp/hs",
                0x3 => "cmp/ge",
                0x4 => "div1",
                0x5 => "dmulu.l",
                0x6 => "cmp/hi",
                0x7 => "cmp/gt",
                0x8 => "sub",
                0xA => "subc",
                0xB => "subv",
                0xC => "add",
                0xD => "dmuls.l",
                0xE => "addc",
                0xF => "addv",
                _ => return None,
            });
        }
        0x4 if op & 15 == 15 => format!("mac.w @{m}+,@{n}+"),
        0x4 => {
            let which = usize::from(op >> 4 & 15);
            let system = || ["mach", "macl", "pr"].get(which);
            let control = || ["sr", "gbr", "vbr"].get(which);
            match op & 15 {
                0x2 => format!("sts.l {},@-{n}", system()?),
                0x3 => format!("stc.l {},@-{n}", control()?),
                0x6 => format!("lds.l @{n}+,{}", system()?),
                0x7 => format!("ldc.l @{n}+,{}", control()?),
                0xA => format!("lds {n},{}", system()?),
                0xE => format!("ldc {n},{}", control()?),
                _ => match byte {
                    0x0B => format!("jsr @{n}"),
                    0x2B => format!("jmp @{n}"),
                    0x1B => format!("tas.b @{n}"),
                    _ => {
                        return one(match byte {
                            0x00 => "shll",
                            0x20 => "shal",
                            0x01 => "shlr",
                            0x21 => "shar",
                            0x04 => "rotl",
                            0x05 => "rotr",
                            0x24 => "rotcl",
                            0x25 => "rotcr",
                            0x08 => "shll2",
                            0x18 => "shll8",
                            0x28 => "shll16",
                            0x09 => "shlr2",
                            0x19 => "shlr8",
                            0x29 => "shlr16",
                            0x10 => "dt",
                            0x11 => "cmp/pz",
                            0x15 => "cmp/pl",
                            _ => return None,
                        });
                    }
                },
            }
        }
        0x5 => format!("mov.l @(${:x},{m}),{n}", (op & 15) * 4),
        0x6 => match op & 15 {
            i @ 0..=2 => format!("mov.{} @{m},{n}", size(i)),
            i @ 4..=6 => format!("mov.{} @{m}+,{n}", size(i)),
            i => {
                return two(match i {
                    0x3 => "mov",
                    0x7 => "not",
                    0x8 => "swap.b",
                    0x9 => "swap.w",
                    0xA => "negc",
                    0xB => "neg",
                    0xC => "extu.b",
                    0xD => "extu.w",
                    0xE => "exts.b",
                    _ => "exts.w",
                });
            }
        },
        0x7 => format!("add #{simm},{n}"),
        0x8 => {
            let d = op & 15;
            let target = next.wrapping_add((i32::from(simm) * 2) as u32);
            match op >> 8 & 15 {
                0x0 => format!("mov.b r0,@(${d:x},{m})"),
                0x1 => format!("mov.w r0,@(${:x},{m})", d * 2),
                0x4 => format!("mov.b @(${d:x},{m}),r0"),
                0x5 => format!("mov.w @(${:x},{m}),r0", d * 2),
                0x8 => format!("cmp/eq #{simm},r0"),
                0x9 => format!("bt ${target:08x}"),
                0xB => format!("bf ${target:08x}"),
                0xD => format!("bt/s ${target:08x}"),
                0xF => format!("bf/s ${target:08x}"),
                _ => return None,
            }
        }
        0x9 => format!(
            "mov.w @(${:08x},pc),{n}",
            next.wrapping_add(u32::from(byte) * 2)
        ),
        c @ (0xA | 0xB) => {
            let disp = i32::from((op << 4) as i16 >> 3);
            format!(
                "{} ${:08x}",
                if c == 0xA { "bra" } else { "bsr" },
                next.wrapping_add(disp as u32)
            )
        }
        0xC => {
            let i = op >> 8 & 15;
            match i {
                0..=2 => format!("mov.{} r0,@(${:x},gbr)", size(i), byte << i),
                3 => format!("trapa #{byte}"),
                4..=6 => format!("mov.{} @(${:x},gbr),r0", size(i), byte << (i & 3)),
                7 => format!(
                    "mova @(${:08x},pc),r0",
                    (next & !3).wrapping_add(u32::from(byte) * 4)
                ),
                _ => {
                    let name = ["tst", "and", "xor", "or"][usize::from(i & 3)];
                    if i < 12 {
                        format!("{name} #${byte:x},r0")
                    } else {
                        format!("{name}.b #${byte:x},@(r0,gbr)")
                    }
                }
            }
        }
        0xD => format!(
            "mov.l @(${:08x},pc),{n}",
            (next & !3).wrapping_add(u32::from(byte) * 4)
        ),
        0xE => format!("mov #{simm},{n}"),
        _ => return None,
    })
}

/// The instruction at the start of `bytes`, which stand at `pc`, and its length (2). A word that is no instruction shows as
/// `.word $xxxx`; with less than two bytes the length is 0.
pub fn disassemble(bytes: &[u8], pc: u32) -> (String, usize) {
    let Some(&[hi, lo]) = bytes.get(..2) else {
        return (String::new(), 0);
    };
    let op = u16::from_be_bytes([hi, lo]);
    (
        text(op, pc).unwrap_or_else(|| format!(".word ${op:04x}")),
        2,
    )
}

/// Whether the instruction is followed by a delay slot.
pub fn has_delay_slot(op: u16) -> bool {
    match op >> 12 {
        0x0 => matches!(op & 0xFF, 0x03 | 0x23) || matches!(op, 0x000B | 0x002B),
        0x4 => matches!(op & 0xFF, 0x0B | 0x2B),
        0x8 => matches!(op >> 8 & 15, 13 | 15),
        0xA | 0xB => true,
        _ => false,
    }
}

/// Whether the instruction calls a subroutine (a debugger steps over it).
pub fn is_call(op: u16) -> bool {
    op >> 12 == 0xB || op & 0xF0FF == 0x400B || op & 0xF0FF == 0x0003
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instructions_read_as_in_the_manual() {
        for (op, want) in [
            (0x7FFCu16, "add #-4,r15"),
            (0x5654, "mov.l @($10,r5),r6"),
            (0x8DFE, "bt/s $06000100"),
            (0xAFFE, "bra $06000100"),
            (0xA001, "bra $06000106"),
            (0xD101, "mov.l @($06000108,pc),r1"),
            (0x9101, "mov.w @($06000106,pc),r1"),
            (0x2F26, "mov.l r2,@-r15"),
            (0x4F22, "sts.l pr,@-r15"),
            (0x6103, "mov r0,r1"),
            (0xC902, "and #$2,r0"),
            (0x401B, "tas.b @r0"),
            (0x000B, "rts"),
            (0xFFFF, ".word $ffff"),
            (0x0032, ".word $0032"),
        ] {
            assert_eq!(
                disassemble(&op.to_be_bytes(), 0x0600_0100),
                (want.into(), 2)
            );
        }
        assert_eq!(disassemble(&[1], 0).1, 0);
    }
}
