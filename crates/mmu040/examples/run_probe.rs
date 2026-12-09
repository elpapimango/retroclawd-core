//! Runs a flat 68040 supervisor program on `rc-m68k` and `rc-mmu040`, the way the Amiga family's probes are run in the
//! reference (a program at $30000 that gets control with A6 = a fake `SysBase` whose `Supervisor()` jumps to A5) and
//! writes the first bytes of RAM to a file.
//!
//! `run_probe BINARY LOAD_ADDRESS OUT [STEPS]`: the program is loaded at `LOAD_ADDRESS` (hex), RAM is 8 MiB, an address
//! outside it reads $FF and swallows writes (the custom chips), the run ends after `STEPS` instructions (default
//! 5 million) or when the long at $400FC reads $600DC0DE, and `OUT` gets RAM $0-$50000.

use m68k::{Bus, BusFault, Cpu, Model, Regs040, Size};
use mmu040::{HasMmu040, Mmu040};

struct Sys {
    ram: Vec<u8>,
    mmu: Mmu040,
}

impl HasMmu040 for Sys {
    fn mmu040(&mut self) -> &mut Mmu040 {
        &mut self.mmu
    }
}

impl Bus for Sys {
    fn read(&mut self, a: u32, s: Size, _fc: m68k::FunctionCode) -> Result<u32, m68k::BusFault> {
        Ok({
            (0..s.bytes() as usize).fold(0u32, |v, i| {
                v << 8 | self.ram.get(a as usize + i).copied().unwrap_or(0xFF) as u32
            })
        })
    }
    fn write(
        &mut self,
        a: u32,
        s: Size,
        v: u32,
        _fc: m68k::FunctionCode,
    ) -> Result<(), m68k::BusFault> {
        let n = s.bytes() as usize;
        for i in 0..n {
            if let Some(b) = self.ram.get_mut(a as usize + i) {
                *b = (v >> (8 * (n - 1 - i))) as u8;
            }
        }
        Ok(())
    }
    fn translate(
        &mut self,
        addr: u32,
        fc: m68k::FunctionCode,
        write: bool,
    ) -> Result<u32, BusFault> {
        mmu040::translate(self, addr, fc, write)
    }
    fn mmu_regs040(&mut self, regs: &Regs040) {
        self.mmu.set_regs(regs);
    }
    fn mmu_op040(&mut self, cpu: &mut Cpu, op: u16) {
        mmu040::execute(cpu, self, op);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 4 {
        eprintln!("usage: run_probe BINARY LOAD_ADDRESS OUT [STEPS]");
        std::process::exit(2);
    }
    let program = std::fs::read(&args[1]).expect("cannot read the program");
    let load = u32::from_str_radix(args[2].trim_start_matches("0x").trim_start_matches('$'), 16)
        .expect("the load address is hex");
    let steps: u64 = args
        .get(4)
        .and_then(|s| s.parse().ok())
        .unwrap_or(5_000_000);
    let mut sys = Sys {
        ram: vec![0; 8 << 20],
        mmu: Mmu040::new(),
    };
    sys.ram[load as usize..load as usize + program.len()].copy_from_slice(&program);
    // a fake SysBase at $1000: Supervisor() (LVO -30) is `jmp (a5)`
    sys.ram[0x1000 - 30..0x1000 - 28].copy_from_slice(&[0x4E, 0xD5]);
    let mut cpu = Cpu::new(Model::M68040);
    cpu.a[7] = 0x7_0000;
    cpu.isp = 0x7_0000;
    cpu.a[6] = 0x1000;
    cpu.pc = load;
    for _ in 0..steps {
        cpu.step(&mut sys);
        if sys.ram[0x400FC..0x40100] == [0x60, 0x0D, 0xC0, 0xDE] {
            break;
        }
    }
    std::fs::write(&args[3], &sys.ram[..0x5_0000]).expect("cannot write the dump");
}
