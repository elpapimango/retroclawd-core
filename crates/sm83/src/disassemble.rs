//! One instruction as text, in the assembler syntax the console's own documents use.

const R: [&str; 8] = ["b", "c", "d", "e", "h", "l", "(hl)", "a"];
const ALU: [&str; 8] = [
    "add a,", "adc a,", "sub ", "sbc a,", "and ", "xor ", "or ", "cp ",
];
const SHIFT: [&str; 8] = ["rlc", "rrc", "rl", "rr", "sla", "sra", "swap", "srl"];
const CC: [&str; 4] = ["nz", "z", "nc", "c"];

/// The text and the length in bytes of the instruction in `bytes`, which stands at `pc`. Missing bytes read as 0.
pub fn disassemble_at(bytes: &[u8], pc: u16) -> (String, usize) {
    let at = |i: usize| bytes.get(i).copied().unwrap_or(0);
    let (op, n) = (at(0), at(1));
    let nn = u16::from_le_bytes([n, at(2)]);
    let r = |i: u8| R[usize::from(i & 7)];
    let cc = |i: u8| CC[usize::from(i >> 3 & 3)];
    let pair = |i: u8| ["bc", "de", "hl", "sp"][usize::from(i >> 4 & 3)];
    let stack = |i: u8| ["bc", "de", "hl", "af"][usize::from(i >> 4 & 3)];
    let jump = || pc.wrapping_add(2).wrapping_add_signed(i16::from(n as i8));
    let one = |s: &str| (s.to_string(), 1);
    match op {
        0x00 => one("nop"),
        0x10 => ("stop".to_string(), 2),
        0x76 => one("halt"),
        0x01 | 0x11 | 0x21 | 0x31 => (format!("ld {},${nn:04x}", pair(op)), 3),
        0x02 | 0x12 => (format!("ld ({}),a", pair(op)), 1),
        0x0A | 0x1A => (format!("ld a,({})", pair(op)), 1),
        0x22 => one("ld (hl+),a"),
        0x32 => one("ld (hl-),a"),
        0x2A => one("ld a,(hl+)"),
        0x3A => one("ld a,(hl-)"),
        0x03 | 0x13 | 0x23 | 0x33 => (format!("inc {}", pair(op)), 1),
        0x0B | 0x1B | 0x2B | 0x3B => (format!("dec {}", pair(op)), 1),
        0x09 | 0x19 | 0x29 | 0x39 => (format!("add hl,{}", pair(op)), 1),
        0x08 => (format!("ld (${nn:04x}),sp"), 3),
        0x07 => one("rlca"),
        0x0F => one("rrca"),
        0x17 => one("rla"),
        0x1F => one("rra"),
        0x27 => one("daa"),
        0x2F => one("cpl"),
        0x37 => one("scf"),
        0x3F => one("ccf"),
        0x18 => (format!("jr ${:04x}", jump()), 2),
        0x20 | 0x28 | 0x30 | 0x38 => (format!("jr {},${:04x}", cc(op), jump()), 2),
        0x04..=0x3F if op & 7 == 4 => (format!("inc {}", r(op >> 3)), 1),
        0x05..=0x3F if op & 7 == 5 => (format!("dec {}", r(op >> 3)), 1),
        0x06..=0x3F => (format!("ld {},${n:02x}", r(op >> 3)), 2),
        0x40..=0x7F => (format!("ld {},{}", r(op >> 3), r(op)), 1),
        0x80..=0xBF => (format!("{}{}", ALU[usize::from(op >> 3 & 7)], r(op)), 1),
        0xC0 | 0xC8 | 0xD0 | 0xD8 => (format!("ret {}", cc(op)), 1),
        0xC9 => one("ret"),
        0xD9 => one("reti"),
        0xC1 | 0xD1 | 0xE1 | 0xF1 => (format!("pop {}", stack(op)), 1),
        0xC5 | 0xD5 | 0xE5 | 0xF5 => (format!("push {}", stack(op)), 1),
        0xC2 | 0xCA | 0xD2 | 0xDA => (format!("jp {},${nn:04x}", cc(op)), 3),
        0xC3 => (format!("jp ${nn:04x}"), 3),
        0xE9 => one("jp hl"),
        0xC4 | 0xCC | 0xD4 | 0xDC => (format!("call {},${nn:04x}", cc(op)), 3),
        0xCD => (format!("call ${nn:04x}"), 3),
        0xCB => {
            let bit = n >> 3 & 7;
            let text = match n >> 6 {
                0 => format!("{} {}", SHIFT[usize::from(bit)], r(n)),
                1 => format!("bit {bit},{}", r(n)),
                2 => format!("res {bit},{}", r(n)),
                _ => format!("set {bit},{}", r(n)),
            };
            (text, 2)
        }
        0xE0 => (format!("ldh ($ff{n:02x}),a"), 2),
        0xF0 => (format!("ldh a,($ff{n:02x})"), 2),
        0xE2 => one("ld ($ff00+c),a"),
        0xF2 => one("ld a,($ff00+c)"),
        0xEA => (format!("ld (${nn:04x}),a"), 3),
        0xFA => (format!("ld a,(${nn:04x})"), 3),
        0xE8 => (format!("add sp,{}", n as i8), 2),
        0xF8 => (format!("ld hl,sp{:+}", n as i8), 2),
        0xF9 => one("ld sp,hl"),
        0xF3 => one("di"),
        0xFB => one("ei"),
        _ if op & 7 == 6 => (format!("{}${n:02x}", ALU[usize::from(op >> 3 & 7)]), 2),
        _ if op & 7 == 7 => (format!("rst ${:02x}", op & 0x38), 1),
        _ => (format!(".db ${op:02x}"), 1),
    }
}
