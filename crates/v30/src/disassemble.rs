//! A disassembler for the V30 and V35, with NEC's mnemonics and register names and `$` for hexadecimal:
//! `mov aw,[bw+ix+$12]`, `add byte [$1234],$05`, `bnz $0120`, `rep movbkw`.
//!
//! - A size word (`byte`, `word`) stands only where no register says the size.
//! - A segment prefix is part of the memory operand (`ds1:[iy]`), or stands in front where there is none to see
//!   (`ds1: movbkb`).
//! - An operation between two registers, or with a constant, has two encodings. The second one has the suffix `.s`
//!   (`mov.s aw,cw`), so that the text says which bytes it came from. The accumulator has short encodings of its own; the
//!   general one has the suffix `.l` there (`add.l al,$05`).

const BYTES: [&str; 8] = ["al", "cl", "dl", "bl", "ah", "ch", "dh", "bh"];
const WORDS: [&str; 8] = ["aw", "cw", "dw", "bw", "sp", "bp", "ix", "iy"];
const SEGMENTS: [&str; 4] = ["ds1", "ps", "ss", "ds0"];
const ALU: [&str; 8] = ["add", "or", "addc", "subc", "and", "sub", "xor", "cmp"];
const SHIFTS: [&str; 8] = ["rol", "ror", "rolc", "rorc", "shl", "shr", "shl.s", "shra"];
const CONDITIONS: [&str; 16] = [
    "bv", "bnv", "bc", "bnc", "bz", "bnz", "bnh", "bh", "bn", "bp", "bpe", "bpo", "blt", "bge",
    "ble", "bgt",
];

/// The bytes after the opcode, read in order. `None` when they run out.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    ip: u16,
    /// A segment prefix no operand has shown yet.
    segment: Option<&'static str>,
}

impl Reader<'_> {
    fn u8(&mut self) -> Option<u8> {
        let b = *self.bytes.get(self.at)?;
        self.at += 1;
        Some(b)
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes([self.u8()?, self.u8()?]))
    }

    fn imm(&mut self, wide: bool) -> Option<String> {
        Some(if wide {
            format!("${:04x}", self.u16()?)
        } else {
            format!("${:02x}", self.u8()?)
        })
    }

    /// Where a relative branch goes; the offset has been read.
    fn target(&self, offset: u16) -> String {
        let next = self.ip.wrapping_add(self.at as u16);
        format!("${:04x}", next.wrapping_add(offset))
    }

    fn short(&mut self) -> Option<String> {
        let d = self.u8()? as i8 as u16;
        Some(self.target(d))
    }

    fn far(&mut self) -> Option<String> {
        let (offset, segment) = (self.u16()?, self.u16()?);
        Some(format!("${segment:04x}:${offset:04x}"))
    }

    fn direct(&mut self) -> Option<String> {
        let a = self.u16()?;
        Some(format!("{}[${a:04x}]", self.take_segment()))
    }

    fn take_segment(&mut self) -> String {
        self.segment
            .take()
            .map(|s| format!("{s}:"))
            .unwrap_or_default()
    }

    /// The r/m operand of a ModR/M byte.
    fn rm(&mut self, modrm: u8, wide: bool) -> Option<String> {
        let r = usize::from(modrm & 7);
        let base = ["bw+ix", "bw+iy", "bp+ix", "bp+iy", "ix", "iy", "bp", "bw"][r];
        let inside = match modrm >> 6 {
            3 => return Some((if wide { WORDS } else { BYTES })[r].into()),
            0 if r == 6 => return self.direct(),
            0 => base.to_string(),
            1 => {
                let d = self.u8()? as i8;
                let sign = if d < 0 { '-' } else { '+' };
                format!("{base}{sign}${:02x}", d.unsigned_abs())
            }
            _ => format!("{base}+${:04x}", self.u16()?),
        };
        Some(format!("{}[{inside}]", self.take_segment()))
    }

    /// The r/m operand with its size in front when it is in memory.
    fn sized(&mut self, modrm: u8, wide: bool) -> Option<String> {
        let text = self.rm(modrm, wide)?;
        Some(match (modrm >= 0xC0, wide) {
            (true, _) => text,
            (_, true) => format!("word {text}"),
            (_, false) => format!("byte {text}"),
        })
    }
}

/// The instruction at `ip` (the offset in its segment, for branch targets) and its length in bytes. What is no
/// instruction, or does not fit in `bytes`, is `.byte $xx` and one byte long.
pub fn disassemble(bytes: &[u8], ip: u16) -> (String, usize) {
    let mut r = Reader {
        bytes,
        at: 0,
        ip,
        segment: None,
    };
    match instruction(&mut r, 0) {
        Some(text) if r.segment.is_none() => (text, r.at),
        _ => (
            format!(".byte ${:02x}", bytes.first().copied().unwrap_or(0)),
            1,
        ),
    }
}

/// Whether a segment prefix changes this instruction although its text shows no operand in memory.
fn uses_segment_silently(op: u8) -> bool {
    matches!(op, 0x6E | 0x6F | 0xA4..=0xA7 | 0xAC | 0xAD | 0xD7)
}

fn is_string(op: u8) -> bool {
    matches!(op, 0x6C..=0x6F | 0xA4..=0xA7 | 0xAA..=0xAF)
}

fn instruction(r: &mut Reader, prefixes: u8) -> Option<String> {
    let op = r.u8()?;
    let w = op & 1 != 0;
    let low = usize::from(op & 7);
    let acc = if w { "aw" } else { "al" };
    let regs = if w { WORDS } else { BYTES };
    // the form of a ModR/M byte: the register field
    let field = |m: u8| usize::from(m >> 3 & 7);
    Some(match op {
        0x26 | 0x2E | 0x36 | 0x3E => {
            let name = SEGMENTS[usize::from(op >> 3 & 3)];
            let next = *r.bytes.get(r.at)?;
            if prefixes & 1 != 0 {
                return None;
            }
            if uses_segment_silently(next) || matches!(next, 0x64 | 0x65 | 0xF0 | 0xF2 | 0xF3) {
                format!("{name}: {}", instruction(r, prefixes | 1)?)
            } else {
                r.segment = Some(name);
                instruction(r, prefixes | 1)?
            }
        }
        0x64 | 0x65 | 0xF2 | 0xF3 => {
            if prefixes & 2 != 0 {
                return None;
            }
            // only a string instruction repeats
            let next = r.bytes[r.at..]
                .iter()
                .copied()
                .find(|b| !matches!(b, 0x26 | 0x2E | 0x36 | 0x3E | 0xF0))?;
            if !is_string(next) {
                return None;
            }
            let name = match op {
                0x64 => "repnc",
                0x65 => "repc",
                0xF2 => "repne",
                _ if matches!(next, 0xA6 | 0xA7 | 0xAE | 0xAF) => "repe",
                _ => "rep",
            };
            format!("{name} {}", instruction(r, prefixes | 2)?)
        }
        0xF0 => {
            if prefixes & 4 != 0 {
                return None;
            }
            format!("buslock {}", instruction(r, prefixes | 4)?)
        }
        0x0F => return extended(r),
        0x00..=0x3F if low < 6 => {
            let name = ALU[usize::from(op >> 3)];
            match low {
                0..=3 => {
                    let m = r.u8()?;
                    let (reg, rm) = (regs[field(m)], r.rm(m, w)?);
                    match (low < 2, m >= 0xC0) {
                        (true, _) => format!("{name} {rm},{reg}"),
                        (false, true) => format!("{name}.s {reg},{rm}"),
                        (false, false) => format!("{name} {reg},{rm}"),
                    }
                }
                _ => format!("{name} {acc},{}", r.imm(w)?),
            }
        }
        0x06 | 0x0E | 0x16 | 0x1E => format!("push {}", SEGMENTS[usize::from(op >> 3)]),
        0x07 | 0x17 | 0x1F => format!("pop {}", SEGMENTS[usize::from(op >> 3)]),
        0x27 => "adj4a".into(),
        0x2F => "adj4s".into(),
        0x37 => "adjba".into(),
        0x3F => "adjbs".into(),
        0x40..=0x47 => format!("inc {}", WORDS[low]),
        0x48..=0x4F => format!("dec {}", WORDS[low]),
        0x50..=0x57 => format!("push {}", WORDS[low]),
        0x58..=0x5F => format!("pop {}", WORDS[low]),
        0x60 => "push r".into(),
        0x61 => "pop r".into(),
        0x62 => {
            let m = r.u8()?;
            if m >= 0xC0 {
                return None;
            }
            format!("chkind {},{}", WORDS[field(m)], r.rm(m, true)?)
        }
        0x63 => format!("brkn {}", r.imm(false)?),
        0x66 | 0x67 => {
            let m = r.u8()?;
            let n = usize::from(op & 1) << 3 | field(m);
            format!("fpo2 ${n:02x},{}", r.rm(m, true)?)
        }
        0x68 => format!("push {}", r.imm(true)?),
        0x6A => format!("push.s {}", r.imm(false)?),
        0x69 | 0x6B => {
            let m = r.u8()?;
            let (reg, rm) = (WORDS[field(m)], r.rm(m, true)?);
            let short = if w && op == 0x6B { ".s" } else { "" };
            format!("mul{short} {reg},{rm},{}", r.imm(op == 0x69)?)
        }
        0x6C | 0x6D => size_name("inmb", "inmw", w),
        0x6E | 0x6F => size_name("outmb", "outmw", w),
        0x70..=0x7F => format!("{} {}", CONDITIONS[usize::from(op & 15)], r.short()?),
        0x80..=0x83 => {
            let m = r.u8()?;
            let rm = r.sized(m, w)?;
            let short = match m & 0xC7 {
                _ if op >= 0x82 => ".s",
                0xC0 => ".l",
                _ => "",
            };
            format!("{}{short} {rm},{}", ALU[field(m)], r.imm(op == 0x81)?)
        }
        0x84..=0x87 => {
            let m = r.u8()?;
            let name = match op {
                0x84 | 0x85 => "test",
                0x87 if m & 0xC7 == 0xC0 && m != 0xC0 => "xch.l",
                _ => "xch",
            };
            format!("{name} {},{}", r.rm(m, w)?, regs[field(m)])
        }
        0x88 | 0x89 => {
            let m = r.u8()?;
            let long = if m == 0x06 { ".l" } else { "" };
            format!("mov{long} {},{}", r.rm(m, w)?, regs[field(m)])
        }
        0x8A | 0x8B => {
            let m = r.u8()?;
            let form = match m {
                0x06 => ".l",
                0xC0.. => ".s",
                _ => "",
            };
            format!("mov{form} {},{}", regs[field(m)], r.rm(m, w)?)
        }
        0x8C | 0x8E => {
            let m = r.u8()?;
            if field(m) > 3 {
                return None;
            }
            let (segment, rm) = (SEGMENTS[field(m)], r.rm(m, true)?);
            if op == 0x8C {
                format!("mov {rm},{segment}")
            } else {
                format!("mov {segment},{rm}")
            }
        }
        0x8D | 0xC4 | 0xC5 => {
            let m = r.u8()?;
            if m >= 0xC0 {
                return None;
            }
            let (reg, rm) = (WORDS[field(m)], r.rm(m, true)?);
            match op {
                0x8D => format!("ldea {reg},{rm}"),
                0xC4 => format!("mov ds1,{reg},{rm}"),
                _ => format!("mov ds0,{reg},{rm}"),
            }
        }
        0x8F => {
            let m = r.u8()?;
            if field(m) != 0 {
                return None;
            }
            let short = if m >= 0xC0 { ".s" } else { "" };
            format!("pop{short} {}", r.sized(m, true)?)
        }
        0x90 => "nop".into(),
        0x91..=0x97 => format!("xch aw,{}", WORDS[low]),
        0x98 => "cvtbw".into(),
        0x99 => "cvtwl".into(),
        0x9A => format!("call far {}", r.far()?),
        0x9B => "poll".into(),
        0x9C => "push psw".into(),
        0x9D => "pop psw".into(),
        0x9E => "mov psw,ah".into(),
        0x9F => "mov ah,psw".into(),
        0xA0 | 0xA1 => format!("mov {acc},{}", r.direct()?),
        0xA2 | 0xA3 => format!("mov {},{acc}", r.direct()?),
        0xA4 | 0xA5 => size_name("movbkb", "movbkw", w),
        0xA6 | 0xA7 => size_name("cmpbkb", "cmpbkw", w),
        0xA8 | 0xA9 => format!("test {acc},{}", r.imm(w)?),
        0xAA | 0xAB => size_name("stmb", "stmw", w),
        0xAC | 0xAD => size_name("ldmb", "ldmw", w),
        0xAE | 0xAF => size_name("cmpmb", "cmpmw", w),
        0xB0..=0xB7 => format!("mov {},{}", BYTES[low], r.imm(false)?),
        0xB8..=0xBF => format!("mov {},{}", WORDS[low], r.imm(true)?),
        0xC0 | 0xC1 | 0xD0..=0xD3 => {
            let m = r.u8()?;
            let rm = r.sized(m, w)?;
            let count = match op {
                0xC0 | 0xC1 => r.imm(false)?,
                0xD0 | 0xD1 => "1".into(),
                _ => "cl".into(),
            };
            format!("{} {rm},{count}", SHIFTS[field(m)])
        }
        0xC2 => format!("ret {}", r.imm(true)?),
        0xC3 => "ret".into(),
        0xC6 | 0xC7 => {
            let m = r.u8()?;
            if field(m) != 0 {
                return None;
            }
            let short = if m >= 0xC0 { ".s" } else { "" };
            format!("mov{short} {},{}", r.sized(m, w)?, r.imm(w)?)
        }
        0xC8 => format!("prepare {},{}", r.imm(true)?, r.imm(false)?),
        0xC9 => "dispose".into(),
        0xCA => format!("retf {}", r.imm(true)?),
        0xCB => "retf".into(),
        0xCC => "brk 3".into(),
        0xCD => format!("brk {}", r.imm(false)?),
        0xCE => "brkv".into(),
        0xCF => "reti".into(),
        0xD4 | 0xD5 => {
            // the second byte has no effect; NEC's assembler writes 10
            if r.u8()? != 10 {
                return None;
            }
            size_name("cvtbd", "cvtdb", w)
        }
        0xD7 => "trans".into(),
        0xD8..=0xDF => {
            let m = r.u8()?;
            format!("fpo1 ${:02x},{}", low << 3 | field(m), r.rm(m, true)?)
        }
        0xE0 => format!("dbnzne {}", r.short()?),
        0xE1 => format!("dbnze {}", r.short()?),
        0xE2 => format!("dbnz {}", r.short()?),
        0xE3 => format!("bcwz {}", r.short()?),
        0xE4 | 0xE5 => format!("in {acc},{}", r.imm(false)?),
        0xE6 | 0xE7 => format!("out {},{acc}", r.imm(false)?),
        0xE8 | 0xE9 => {
            let d = r.u16()?;
            format!("{} {}", if w { "br" } else { "call" }, r.target(d))
        }
        0xEA => format!("br far {}", r.far()?),
        0xEB => format!("br short {}", r.short()?),
        0xEC | 0xED => format!("in {acc},dw"),
        0xEE | 0xEF => format!("out dw,{acc}"),
        0xF1 => format!("brks {}", r.imm(false)?),
        0xF4 => "halt".into(),
        0xF5 => "not1 cy".into(),
        0xF6 | 0xF7 => {
            let m = r.u8()?;
            let rm = r.sized(m, w)?;
            match field(m) {
                0 if m == 0xC0 => format!("test.l {rm},{}", r.imm(w)?),
                0 => format!("test {rm},{}", r.imm(w)?),
                1 => format!("test.s {rm},{}", r.imm(w)?),
                n => format!(
                    "{} {rm}",
                    ["not", "neg", "mulu", "mul", "divu", "div"][n - 2]
                ),
            }
        }
        0xF8 => "clr1 cy".into(),
        0xF9 => "set1 cy".into(),
        0xFA => "di".into(),
        0xFB => "ei".into(),
        0xFC => "clr1 dir".into(),
        0xFD => "set1 dir".into(),
        0xFE | 0xFF => {
            let m = r.u8()?;
            let short = if w && m >= 0xC0 { ".s" } else { "" };
            match field(m) {
                0 => format!("inc{short} {}", r.sized(m, w)?),
                1 => format!("dec{short} {}", r.sized(m, w)?),
                2 if w => format!("call {}", r.rm(m, true)?),
                4 if w => format!("br {}", r.rm(m, true)?),
                3 if w && m < 0xC0 => format!("call far {}", r.rm(m, true)?),
                5 if w && m < 0xC0 => format!("br far {}", r.rm(m, true)?),
                6 if w => format!("push{short} {}", r.sized(m, true)?),
                _ => return None,
            }
        }
        _ => return None,
    })
}

fn size_name(byte: &str, word: &str, wide: bool) -> String {
    if wide { word } else { byte }.into()
}

/// The instructions after the byte `0F`.
fn extended(r: &mut Reader) -> Option<String> {
    let op = r.u8()?;
    let register = |r: &mut Reader| {
        let m = r.u8()?;
        (m >= 0xC0 && m & 0x38 == 0).then(|| WORDS[usize::from(m & 7)])
    };
    Some(match op {
        0x10..=0x1F => {
            let m = r.u8()?;
            if m & 0x38 != 0 {
                return None;
            }
            let rm = r.sized(m, op & 1 != 0)?;
            let bit = if op < 0x18 {
                "cl".into()
            } else {
                r.imm(false)?
            };
            let name = ["test1", "clr1", "set1", "not1"][usize::from(op >> 1 & 3)];
            format!("{name} {rm},{bit}")
        }
        0x20 => "add4s".into(),
        0x22 => "sub4s".into(),
        0x26 => "cmp4s".into(),
        0x25 => "movspa".into(),
        0x28 | 0x2A => {
            let m = r.u8()?;
            if m & 0x38 != 0 {
                return None;
            }
            format!(
                "{} {}",
                if op == 0x28 { "rol4" } else { "ror4" },
                r.sized(m, false)?
            )
        }
        0x2D => format!("brkcs {}", register(r)?),
        0x31 | 0x33 => {
            let m = r.u8()?;
            if m < 0xC0 {
                return None;
            }
            let name = if op == 0x31 { "ins" } else { "ext" };
            format!(
                "{name} {},{}",
                BYTES[usize::from(m & 7)],
                BYTES[usize::from(m >> 3 & 7)]
            )
        }
        0x39 | 0x3B => {
            let m = r.u8()?;
            if m < 0xC0 || m & 0x38 != 0 {
                return None;
            }
            let name = if op == 0x39 { "ins" } else { "ext" };
            format!("{name} {},{}", BYTES[usize::from(m & 7)], r.imm(false)?)
        }
        0x91 => "retrbi".into(),
        0x92 => "fint".into(),
        0x94 => format!("tsksw {}", register(r)?),
        0x95 => format!("movspb {}", register(r)?),
        0x9C => {
            let (sfr, bit) = (r.imm(false)?, r.imm(false)?);
            format!("btclr {sfr},{bit},{}", r.short()?)
        }
        0x9E => "stop".into(),
        0xFF => format!("brkem {}", r.imm(false)?),
        _ => return None,
    })
}
