//! The 68000 engine takes its clock accounting from a timing type: a different timing changes the clocks and nothing else.

use m68k::m68000::{BusCycles, Cpu, Timing};
use m68k::{Bus, BusFault, FunctionCode, Size};

/// Every bus cycle and internal interval costs twice as much.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Doubled;

impl Timing for Doubled {
    fn read(self, _size: Size, _instruction: bool) -> u32 {
        8
    }
    fn write(self, _size: Size) -> u32 {
        8
    }
    fn idle(self, n: u32) -> u32 {
        2 * n
    }
}

const PROGRAM: u32 = 0x1000;

#[derive(Default)]
struct Recorder {
    mem: Vec<u8>,
    /// (write, address, bytes, function code)
    cycles: Vec<(bool, u32, u32, u8)>,
    synced: u32,
}

impl Recorder {
    fn new() -> Self {
        let mut r = Recorder {
            mem: vec![0; 0x1_0000],
            ..Default::default()
        };
        for (at, value) in [(0, 0x8000u32), (4, PROGRAM)] {
            r.mem[at..at + 4].copy_from_slice(&value.to_be_bytes());
        }
        let program: [u16; 12] = [
            0x7005, // moveq #5,d0
            0x21C0, 0x3000, // move.l d0,$3000.w
            0xC0FC, 0x0007, // mulu #7,d0
            0xD078, 0x3000, // add.w $3000.w,d0
            0x6102, // bsr.s to the rts
            0x6002, // bra.s to the nop
            0x4E75, // rts
            0x4E71, // nop
            0x4E71, // nop
        ];
        for (i, w) in program.iter().enumerate() {
            let at = PROGRAM as usize + 2 * i;
            r.mem[at..at + 2].copy_from_slice(&w.to_be_bytes());
        }
        r
    }
}

impl Bus for Recorder {
    fn read(&mut self, addr: u32, size: Size, fc: FunctionCode) -> Result<u32, BusFault> {
        self.cycles.push((false, addr, size.bytes(), fc.0));
        let a = addr as usize;
        Ok(self.mem[a..a + size.bytes() as usize]
            .iter()
            .fold(0, |v, &b| v << 8 | u32::from(b)))
    }

    fn write(
        &mut self,
        addr: u32,
        size: Size,
        value: u32,
        fc: FunctionCode,
    ) -> Result<(), BusFault> {
        self.cycles.push((true, addr, size.bytes(), fc.0));
        let (a, n) = (addr as usize, size.bytes() as usize);
        self.mem[a..a + n].copy_from_slice(&value.to_be_bytes()[4 - n..]);
        Ok(())
    }

    fn sync(&mut self, clocks: u32) {
        self.synced += clocks;
    }
}

/// Runs the program; the registers, the clocks of each step and the bus after it.
fn run<T: Timing>(mut cpu: Cpu<T>) -> (Vec<u32>, Vec<u32>, Recorder) {
    let mut bus = Recorder::new();
    cpu.reset(&mut bus);
    let steps = (0..8).map(|_| cpu.step(&mut bus)).collect();
    let mut regs = cpu.d.to_vec();
    regs.extend(cpu.a);
    regs.extend([cpu.pc, u32::from(cpu.sr())]);
    (regs, steps, bus)
}

#[test]
fn a_timing_changes_the_clocks_and_nothing_else() {
    let (regs, clocks, bus) = run(Cpu::new());
    let (regs2, clocks2, bus2) = run(Cpu::with_timing(Doubled));
    assert_eq!(regs, regs2);
    assert_eq!(bus.mem, bus2.mem);
    assert_eq!(
        bus.cycles, bus2.cycles,
        "the same bus transactions in the same order"
    );
    let doubled: Vec<u32> = clocks.iter().map(|c| 2 * c).collect();
    assert_eq!(clocks2, doubled);
}

#[test]
fn the_bus_is_synced_with_the_clocks_the_timing_charged() {
    let exact = run(Cpu::<BusCycles>::new()).2.synced;
    let doubled = run(Cpu::with_timing(Doubled)).2.synced;
    assert!(exact > 0, "mulu has internal clocks");
    assert_eq!(doubled, 2 * exact);
}
