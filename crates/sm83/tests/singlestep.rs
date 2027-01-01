//! The SingleStepTests SM83 suite (`RC_SST_SM83` = the folder with `00.json` ... `cb ff.json`, from
//! `scripts/fetch_singlesteptests.sh sm83`; never committed): every case's final registers and memory, and each machine
//! cycle's access.
//!
//! `STOP` (`10.json`) is the one file left out: the suite counts it as one byte and three cycles, Pan Docs ("Reducing Power
//! Consumption") as normally two bytes, which is what this core does. `HALT` is recorded with two cycles of waiting behind it.

use serde_json::Value;
use sm83::{Bus, Cpu, Mode};
use std::collections::HashMap;

/// An access, `None` for a cycle without one.
type Cycle = Option<(u16, u8, bool)>;

#[derive(Default)]
struct Mem {
    ram: HashMap<u16, u8>,
    log: Vec<Cycle>,
}

impl Bus for Mem {
    fn read(&mut self, address: u16) -> u8 {
        let v = self.ram.get(&address).copied().unwrap_or(0);
        self.log.push(Some((address, v, false)));
        v
    }
    fn write(&mut self, address: u16, value: u8) {
        self.log.push(Some((address, value, true)));
        self.ram.insert(address, value);
    }
    fn idle(&mut self) {
        self.log.push(None);
    }
    fn pending(&self) -> u8 {
        0
    }
    fn acknowledge(&mut self, _: u8) {}
    fn stop(&mut self) -> bool {
        false
    }
}

fn num(v: &Value) -> u16 {
    u16::try_from(v.as_u64().unwrap()).unwrap()
}

fn ram_of(state: &Value) -> Vec<(u16, u8)> {
    let pairs = state["ram"].as_array().unwrap();
    pairs
        .iter()
        .map(|p| (num(&p[0]), num(&p[1]) as u8))
        .collect()
}

fn registers(cpu: &Cpu) -> [u16; 11] {
    let b = |v: u8| u16::from(v);
    [
        cpu.pc,
        cpu.sp,
        b(cpu.a),
        b(cpu.b),
        b(cpu.c),
        b(cpu.d),
        b(cpu.e),
        b(cpu.f),
        b(cpu.h),
        b(cpu.l),
        u16::from(cpu.ime),
    ]
}

fn cpu_of(state: &Value) -> Cpu {
    let byte = |key: &str| num(&state[key]) as u8;
    let mut cpu = Cpu::new();
    cpu.pc = num(&state["pc"]);
    cpu.sp = num(&state["sp"]);
    (cpu.a, cpu.f) = (byte("a"), byte("f"));
    (cpu.b, cpu.c) = (byte("b"), byte("c"));
    (cpu.d, cpu.e) = (byte("d"), byte("e"));
    (cpu.h, cpu.l) = (byte("h"), byte("l"));
    cpu.ime = byte("ime") != 0;
    cpu
}

fn cycles_of(case: &Value) -> Vec<Cycle> {
    let all = case["cycles"].as_array().unwrap();
    all.iter()
        .map(|c| {
            let pins = c.get(2).and_then(Value::as_str).unwrap_or("");
            let access = pins.contains(['r', 'w']);
            access.then(|| (num(&c[0]), num(&c[1]) as u8, pins.contains('w')))
        })
        .collect()
}

#[test]
fn singlestep_sm83() {
    let Ok(dir) = std::env::var("RC_SST_SM83") else {
        eprintln!("RC_SST_SM83 is not set: skipping the SingleStepTests suite");
        return;
    };
    let (mut total, mut failed) = (0, 0);
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        if path.file_name().is_some_and(|n| n == "10.json") {
            eprintln!("10.json (STOP): left out, see the top of this file");
            continue;
        }
        let cases: Vec<Value> =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let mut bad = 0;
        for case in &cases {
            let mut cpu = cpu_of(&case["initial"]);
            let mut mem = Mem::default();
            mem.ram.extend(ram_of(&case["initial"]));
            cpu.step(&mut mem);
            let want = cpu_of(&case["final"]);
            let cycles = cycles_of(case);
            while cpu.mode == Mode::Halt && mem.log.len() < cycles.len() {
                cpu.step(&mut mem);
            }
            let same_ram = ram_of(&case["final"])
                .iter()
                .all(|(a, v)| mem.ram.get(a).copied().unwrap_or(0) == *v);
            if registers(&cpu) != registers(&want) || !same_ram || mem.log != cycles {
                if bad == 0 {
                    eprintln!(
                        "{}:\n  got  {:04X?} {:04X?}\n  want {:04X?} {cycles:04X?} memory {same_ram}",
                        case["name"],
                        registers(&cpu),
                        mem.log,
                        registers(&want)
                    );
                }
                bad += 1;
            }
        }
        if bad > 0 {
            eprintln!("{}: {bad} of {} cases", path.display(), cases.len());
        }
        total += cases.len();
        failed += bad;
    }
    eprintln!("{total} cases, {failed} failed");
    assert!(total > 0, "no test files in {dir}");
    assert_eq!(failed, 0);
}
