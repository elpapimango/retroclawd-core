//! One CPU type with both engines behind it.

use m68k::{Bus, BusFault, FunctionCode, Model, Processor, Size};

const PROGRAM: u32 = 0x1000;

struct Ram(Vec<u8>);

impl Ram {
    fn new() -> Self {
        let mut r = Ram(vec![0; 0x1_0000]);
        for (at, value) in [(0, 0x8000u32), (4, PROGRAM)] {
            r.0[at..at + 4].copy_from_slice(&value.to_be_bytes());
        }
        // moveq #5,d0 ; addq.l #1,d0 ; move.l d0,$3000.w
        for (i, w) in [0x7005u16, 0x5280, 0x21C0, 0x3000].iter().enumerate() {
            let at = PROGRAM as usize + 2 * i;
            r.0[at..at + 2].copy_from_slice(&w.to_be_bytes());
        }
        r
    }
}

impl Bus for Ram {
    fn read(&mut self, addr: u32, size: Size, _fc: FunctionCode) -> Result<u32, BusFault> {
        let a = addr as usize;
        Ok(self.0[a..a + size.bytes() as usize]
            .iter()
            .fold(0, |v, &b| v << 8 | u32::from(b)))
    }

    fn write(
        &mut self,
        addr: u32,
        size: Size,
        value: u32,
        _fc: FunctionCode,
    ) -> Result<(), BusFault> {
        let (a, n) = (addr as usize, size.bytes() as usize);
        self.0[a..a + n].copy_from_slice(&value.to_be_bytes()[4 - n..]);
        Ok(())
    }
}

#[test]
fn the_68000_gets_the_exact_engine_and_every_other_model_the_family_one() {
    assert!(matches!(
        Processor::new(Model::M68000),
        Processor::M68000(_)
    ));
    for model in [
        Model::M68008,
        Model::M68010,
        Model::M68020,
        Model::M68030,
        Model::M68040,
    ] {
        assert!(
            matches!(Processor::new(model), Processor::M68k(_)),
            "{model:?}"
        );
    }
}

#[test]
fn both_engines_run_a_program_through_the_same_methods() {
    for model in [Model::M68000, Model::M68020] {
        let mut ram = Ram::new();
        let mut cpu = Processor::new(model);
        cpu.reset(&mut ram);
        cpu.set_ipl(0);
        assert_eq!(cpu.pc(), PROGRAM, "{model:?}");
        for _ in 0..3 {
            assert!(cpu.step(&mut ram) > 0);
        }
        let (d, a) = cpu.registers();
        assert_eq!(d[0], 6, "{model:?}");
        assert_eq!(a[7], 0x8000, "a7 is the stack pointer in both");
        assert_eq!(ram.0[0x3003], 6);
        assert_eq!(cpu.pc(), PROGRAM + 8);
        cpu.set_pc(0x2000);
        assert_eq!(cpu.pc(), 0x2000);
        assert_eq!(cpu.sr() & 0x2000, 0x2000, "supervisor");
    }
}

#[test]
fn the_saved_state_has_the_layout_the_amiga_used() {
    let json = serde_json::to_string(&Processor::new(Model::M68000)).unwrap();
    assert!(json.starts_with(r#"{"M68000":{"d":"#), "{json}");
    let json = serde_json::to_string(&Processor::new(Model::M68020)).unwrap();
    assert!(json.starts_with(r#"{"M68k":{"d":"#), "{json}");
    let back: Processor = serde_json::from_str(&json).unwrap();
    assert!(back.same_kind(&Processor::new(Model::M68030)));
    assert!(!back.same_kind(&Processor::new(Model::M68000)));
}
