//! The SingleStepTests V30 suite, recorded from a real chip and never committed: `scripts/fetch_singlesteptests.sh v30
//! <folder>`, then `RC_SST_V30=<folder>`. In its subfolder `core` every case is one instruction, in `interrupts` one that
//! begins with the trap flag, INT or NMI active.
//!
//! The registers, flags and memory at the end are compared. NEC leaves some flags undefined; the chip gives them fixed
//! values and the core gives the same, so the suite's masks are not used. The bus cycles are not compared: the core's clocks
//! are a model.
//!
//! `RC_SST_V30_OPS=00,F7.6` limits the files; `RC_SST_V30_SHOW=10` prints that many failures of each.

use crate::{Bus, Cpu};
use std::collections::HashMap;
use std::io::Read;

#[derive(Default)]
struct Machine(HashMap<u32, u8>);

impl Bus for Machine {
    fn read8(&mut self, addr: u32) -> u8 {
        *self.0.get(&addr).unwrap_or(&0x90)
    }
    fn write8(&mut self, addr: u32, value: u8) {
        self.0.insert(addr, value);
    }
    fn in8(&mut self, _: u16) -> u8 {
        0xFF
    }
    fn out8(&mut self, _: u16, _: u8) {}
    /// What the recording had on its data bus.
    fn interrupt_vector(&mut self) -> u8 {
        0x20
    }
}

/// The chunks of a MOO file: a four-letter tag, a length and the contents.
struct Chunks<'a>(&'a [u8]);

impl<'a> Iterator for Chunks<'a> {
    type Item = (&'a [u8], &'a [u8]);
    fn next(&mut self) -> Option<Self::Item> {
        if self.0.len() < 8 {
            return None;
        }
        let (tag, rest) = self.0.split_at(4);
        let (length, rest) = rest.split_at(4);
        let (body, rest) = rest.split_at(u32::from_le_bytes(length.try_into().unwrap()) as usize);
        self.0 = rest;
        Some((tag, body))
    }
}

/// The registers a chunk gives, in the suite's order: AX BX CX DX CS SS DS ES SP BP SI DI IP FLAGS.
fn registers(body: &[u8]) -> [Option<u16>; 16] {
    let words: Vec<u16> = body
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let mut values = words[1..].iter();
    std::array::from_fn(|i| (words[0] >> i & 1 != 0).then(|| *values.next().unwrap()))
}

#[derive(Default)]
struct State {
    regs: [Option<u16>; 16],
    ram: Vec<(u32, u8)>,
}

fn state(body: &[u8]) -> State {
    let mut s = State::default();
    for (tag, body) in Chunks(body) {
        match tag {
            b"REGS" => s.regs = registers(body),
            b"RAM " => {
                s.ram = body[4..]
                    .as_chunks::<5>()
                    .0
                    .iter()
                    .map(|c| (u32::from_le_bytes(c[..4].try_into().unwrap()), c[4]))
                    .collect();
            }
            _ => {}
        }
    }
    s
}

fn load(cpu: &mut Cpu, regs: &[Option<u16>; 16]) {
    let v = |i: usize| regs[i].unwrap_or(0);
    cpu.r = [v(0), v(2), v(3), v(1), v(8), v(9), v(10), v(11)];
    cpu.s = [v(7), v(4), v(5), v(6)];
    cpu.ip = v(12);
    cpu.set_psw(v(13));
}

fn dump(cpu: &Cpu) -> [u16; 14] {
    let (r, s) = (cpu.r, cpu.s);
    [
        r[0],
        r[3],
        r[1],
        r[2],
        s[1],
        s[2],
        s[3],
        s[0],
        r[4],
        r[5],
        r[6],
        r[7],
        cpu.ip,
        cpu.psw(),
    ]
}

/// One case of a file.
#[derive(Default)]
struct Case {
    name: String,
    bytes: Vec<u8>,
    initial: State,
    wanted: State,
    /// The INT and NMI pins.
    int: bool,
    nmi: bool,
}

fn case(body: &[u8]) -> Case {
    let mut case = Case::default();
    for (tag, body) in Chunks(&body[4..]) {
        match tag {
            b"NAME" => case.name = String::from_utf8_lossy(&body[4..]).into_owned(),
            b"BYTS" => case.bytes = body[4..].to_vec(),
            b"INIT" => case.initial = state(body),
            b"FINA" => case.wanted = state(body),
            b"CYCL" => {
                // 15 bytes a clock, the first with the pins; they may go up a few clocks in, still before the instruction
                let pins = body[4..]
                    .as_chunks::<15>()
                    .0
                    .iter()
                    .fold(0, |all, clock| all | clock[0]);
                (case.int, case.nmi) = (pins & 0x10 != 0, pins & 0x20 != 0);
            }
            _ => {}
        }
    }
    case
}

/// What differs from the state the chip ended in.
fn differences(case: &Case, cpu: &Cpu, bus: &mut Machine) -> String {
    const NAMES: [&str; 14] = [
        "ax", "bx", "cx", "dx", "cs", "ss", "ds", "es", "sp", "bp", "si", "di", "ip", "flags",
    ];
    let got = dump(cpu);
    let mut wrong = String::new();
    for (i, name) in NAMES.iter().enumerate() {
        let was = case.initial.regs[i].unwrap_or(0);
        let want = case.wanted.regs[i].unwrap_or(was);
        if got[i] != want {
            wrong += &format!(" {name}={:04X} want {want:04X} (was {was:04X})", got[i]);
        }
    }
    for (a, v) in &case.wanted.ram {
        let g = bus.read8(*a);
        if g != *v {
            wrong += &format!(" [{a:05X}]={g:02X} want {v:02X}");
        }
    }
    wrong
}

/// Runs every file of a subfolder through `run`, which says what is wrong with a case.
fn suite(folder: &str, run: impl Fn(&Case) -> String) {
    let Ok(dir) = std::env::var("RC_SST_V30") else {
        eprintln!("RC_SST_V30 is not set: skipping the SingleStepTests suite");
        return;
    };
    let dir = format!("{dir}/{folder}");
    let only: Option<Vec<String>> = std::env::var("RC_SST_V30_OPS")
        .ok()
        .map(|s| s.split(',').map(str::to_uppercase).collect());
    let show: usize = std::env::var("RC_SST_V30_SHOW")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(3);
    let mut files: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter_map(|n| n.strip_suffix(".MOO.gz").map(str::to_string))
        .filter(|n| only.as_ref().is_none_or(|o| o.contains(n)))
        .collect();
    files.sort();
    assert!(!files.is_empty(), "no test files in {dir}");
    let (mut total, mut failed) = (0, 0);
    for f in &files {
        let mut data = Vec::new();
        let file = std::fs::File::open(format!("{dir}/{f}.MOO.gz")).unwrap();
        flate2::read::GzDecoder::new(std::io::BufReader::new(file))
            .read_to_end(&mut data)
            .unwrap();
        let (mut cases, mut bad) = (0, 0);
        for (_, body) in Chunks(&data).filter(|(tag, _)| *tag == b"TEST") {
            cases += 1;
            let case = case(body);
            let wrong = run(&case);
            if !wrong.is_empty() {
                bad += 1;
                if bad <= show {
                    let wrong = &wrong[..wrong.len().min(400)];
                    eprintln!("{f} #{cases} {} {:02X?}:{wrong}", case.name, case.bytes);
                }
            }
        }
        if bad > 0 {
            eprintln!("{f}: {bad} of {cases} wrong");
        }
        total += cases;
        failed += bad;
    }
    eprintln!("{total} cases in {} files, {failed} wrong", files.len());
    assert_eq!(failed, 0);
}

fn start(case: &Case) -> (Cpu, Machine) {
    let mut cpu = Cpu::new();
    load(&mut cpu, &case.initial.regs);
    (cpu, Machine(case.initial.ram.iter().copied().collect()))
}

#[test]
fn instructions() {
    suite("core", |case| {
        let (mut cpu, mut bus) = start(case);
        cpu.step(&mut bus, i32::MAX);
        differences(case, &cpu, &mut bus)
    });
}

/// The chip stops at the first instruction of the handler; how many it ran before is not recorded, so the state is compared
/// at every instruction boundary and before the handler's first instruction. The return address on the stack tells a wrong
/// boundary from the right one.
#[test]
fn interrupts() {
    suite("interrupts", |case| {
        let (mut cpu, mut bus) = start(case);
        cpu.trapping = cpu.trap;
        cpu.set_int(case.int);
        cpu.set_nmi(case.nmi);
        // the pins are looked at when the instruction ends
        cpu.hold = true;
        // an interrupt gets into a repeated instruction after its first repetition
        let budget = if cpu.trap || case.nmi || case.int && cpu.interrupt {
            1
        } else {
            i32::MAX
        };
        let mut first = String::new();
        for _ in 0..4 {
            cpu.step(&mut bus, budget);
            if cpu.may_interrupt() {
                cpu.interrupted(&mut bus);
            }
            let wrong = differences(case, &cpu, &mut bus);
            if wrong.is_empty() {
                return wrong;
            }
            if first.is_empty() {
                first = wrong;
            }
        }
        first
    });
}

/// NEC's name of an instruction the suite calls by Intel's, from the tables of the two in NEC's user's manual.
fn nec(intel: &str) -> &str {
    const NAMES: &[(&str, &str)] = &[
        ("aaa", "adjba"),
        ("aad", "cvtdb"),
        ("aam", "cvtbd"),
        ("aas", "adjbs"),
        ("adc", "addc"),
        ("bext", "ext"),
        ("bins", "ins"),
        ("bound", "chkind"),
        ("cbw", "cvtbw"),
        ("clc", "clr1 cy"),
        ("cld", "clr1 dir"),
        ("cli", "di"),
        ("cmc", "not1 cy"),
        ("cmpsb", "cmpbkb"),
        ("cmpsw", "cmpbkw"),
        ("cwd", "cvtwl"),
        ("daa", "adj4a"),
        ("das", "adj4s"),
        ("div", "divu"),
        ("enter", "prepare"),
        ("esc", "fpo1"),
        ("idiv", "div"),
        ("imul", "mul"),
        ("insb", "inmb"),
        ("insw", "inmw"),
        ("int", "brk"),
        ("int3", "brk 3"),
        ("into", "brkv"),
        ("iret", "reti"),
        ("jb", "bc"),
        ("jbe", "bnh"),
        ("jcxz", "bcwz"),
        ("jl", "blt"),
        ("jle", "ble"),
        ("jmp", "br"),
        ("jnb", "bnc"),
        ("jnbe", "bh"),
        ("jnl", "bge"),
        ("jnle", "bgt"),
        ("jno", "bnv"),
        ("jnp", "bpo"),
        ("jns", "bp"),
        ("jnz", "bnz"),
        ("jo", "bv"),
        ("jp", "bpe"),
        ("js", "bn"),
        ("jz", "bz"),
        ("lahf", "mov ah,psw"),
        ("lds", "mov ds0"),
        ("lea", "ldea"),
        ("leave", "dispose"),
        ("les", "mov ds1"),
        ("lodsb", "ldmb"),
        ("lodsw", "ldmw"),
        ("loop", "dbnz"),
        ("loope", "dbnze"),
        ("loopne", "dbnzne"),
        ("movsb", "movbkb"),
        ("movsw", "movbkw"),
        ("mul", "mulu"),
        ("outsb", "outmb"),
        ("outsw", "outmw"),
        ("popa", "pop r"),
        ("popf", "pop psw"),
        ("pusha", "push r"),
        ("pushf", "push psw"),
        ("rcl", "rolc"),
        ("rcr", "rorc"),
        ("sahf", "mov psw,ah"),
        ("sar", "shra"),
        ("sbb", "subc"),
        ("scasb", "cmpmb"),
        ("scasw", "cmpmw"),
        ("stc", "set1 cy"),
        ("std", "set1 dir"),
        ("sti", "ei"),
        ("stosb", "stmb"),
        ("stosw", "stmw"),
        ("xchg", "xch"),
        ("xlatb", "trans"),
    ];
    NAMES
        .iter()
        .find(|(i, _)| *i == intel)
        .map_or(intel, |(_, n)| n)
}

/// The disassembler against the suite's own: the name and the length of every instruction. A form it does not know (a prefix
/// without use, or one that is there twice) must come out as a single byte.
#[test]
fn disassembly() {
    const PREFIXES: [&str; 14] = [
        "lock", "rep", "repe", "repne", "repnc", "repc", "cs", "ds", "es", "ss", "buslock", "ds1:",
        "ps:", "ds0:",
    ];
    suite("core", |case| {
        let mut bytes = case.bytes.clone();
        bytes.resize(16, 0x90);
        let (text, length) =
            crate::disassemble::disassemble(&bytes, case.initial.regs[12].unwrap());
        if text == format!(".byte ${:02x}", bytes[0]) && length == 1 {
            return String::new();
        }
        let bare = |mut t: &str| {
            while let Some((word, rest)) = t.split_once(' ')
                && (PREFIXES.contains(&word) || word == "ss:")
            {
                t = rest;
            }
            t.replacen(".s ", " ", 1).replacen(".l ", " ", 1)
        };
        let name = bare(&case.name);
        let intel = name.split(' ').next().unwrap();
        // ends like the name, or goes on with an operand
        let rest = bare(&text);
        let same = rest
            .strip_prefix(nec(intel))
            .is_some_and(|r| r.is_empty() || r.starts_with([' ', ',']));
        if same && length == case.bytes.len() {
            String::new()
        } else {
            format!(" {text} ({length} bytes)")
        }
    });
}
