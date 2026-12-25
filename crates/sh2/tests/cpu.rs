//! The core against a flat memory: instruction results worked out from the manual's definitions, exceptions, interrupts, the
//! cache, DMA and saved states.

use sh2::{Bus, Cpu, Size, disassemble};

const CODE: u32 = 0x0400;
const STACK: u32 = 0x8000;

struct Ram {
    bytes: Vec<u8>,
    wait: u64,
    irl: u8,
    dreq: u32,
    log: Vec<(u32, Size, Option<u32>)>,
}

impl Bus for Ram {
    fn read(&mut self, addr: u32, size: Size, now: u64) -> (u32, u64) {
        self.log.push((addr, size, None));
        let v = (0..size.bytes()).fold(0, |v, i| {
            v << 8 | u32::from(self.bytes[(addr + i) as usize & 0xFFFF])
        });
        (v, now + self.wait)
    }
    fn write(&mut self, addr: u32, size: Size, value: u32, now: u64) -> u64 {
        self.log.push((addr, size, Some(value)));
        for i in 0..size.bytes() {
            self.bytes[(addr + i) as usize & 0xFFFF] =
                (value >> (8 * (size.bytes() - 1 - i))) as u8;
        }
        now + self.wait
    }
    fn irl(&mut self) -> u8 {
        self.irl
    }
    fn dreq(&mut self, _: usize, _: u64) -> bool {
        let on = self.dreq > 0;
        self.dreq = self.dreq.saturating_sub(1);
        on
    }
}

impl Ram {
    fn long(&self, a: usize) -> u32 {
        u32::from_be_bytes(self.bytes[a..a + 4].try_into().unwrap())
    }
    fn set(&mut self, a: usize, v: u32) {
        self.bytes[a..a + 4].copy_from_slice(&v.to_be_bytes());
    }
}

fn machine(code: &[u16]) -> (Cpu, Ram) {
    let mut ram = Ram {
        bytes: vec![0; 0x10000],
        wait: 0,
        irl: 0,
        dreq: 0,
        log: Vec::new(),
    };
    ram.set(0, CODE);
    ram.set(4, STACK);
    for i in 2..128 {
        ram.set(4 * i, 0x1000 + 0x10 * i as u32);
    }
    // where the vectors lead: SLEEP
    for a in (0x1000..0x2000).step_by(2) {
        ram.bytes[a + 1] = 0x1B;
    }
    for (i, w) in code.iter().enumerate() {
        ram.bytes[CODE as usize + 2 * i..][..2].copy_from_slice(&w.to_be_bytes());
    }
    let mut cpu = Cpu::new(false);
    cpu.reset(&mut ram);
    (cpu, ram)
}

fn run(code: &[u16], steps: usize, set: impl Fn(&mut Cpu, &mut Ram)) -> (Cpu, Ram) {
    let (mut cpu, mut ram) = machine(code);
    set(&mut cpu, &mut ram);
    for _ in 0..steps {
        cpu.step(&mut ram);
    }
    (cpu, ram)
}

#[test]
fn reset_takes_pc_and_stack_from_the_vectors_and_masks_interrupts() {
    let (cpu, _) = machine(&[]);
    assert_eq!(
        (cpu.pc, cpu.r[15], cpu.sr(), cpu.vbr),
        (CODE, STACK, 0xF0, 0)
    );
}

#[test]
fn every_word_the_disassembler_knows_runs_and_the_others_are_illegal() {
    // (TRAPA #4 leads to the illegal instruction's vector by itself)
    for op in (0..=0xFFFFu16).filter(|&op| op != 0xC304) {
        // r1.. point at even longwords, so no access is misaligned
        let (cpu, _) = run(&[op, 9, 9], 1, |c, _| {
            c.r = [0x4000; 16];
            c.gbr = 0x4000;
            c.pr = 0x4000;
            c.r[0] = 0;
        });
        let known = !disassemble::disassemble(&op.to_be_bytes(), CODE)
            .0
            .starts_with('.');
        let illegal = cpu.pc == 0x1040 && cpu.r[15] == 0x3FF8;
        assert_eq!(known, !illegal, "{op:04x} at {:x}", cpu.pc);
    }
}

#[test]
fn arithmetic_with_carry_borrow_and_overflow() {
    // each: opcode for r2 (source), r1 (destination); T before; r1, r2; result, T after
    for (op, t, a, b, want, t2) in [
        (0x312Eu16, true, 0xFFFF_FFFFu32, 0u32, 0u32, true),
        (0x312E, true, 1, 2, 4, false),
        (0x312F, false, 0x7FFF_FFFF, 1, 0x8000_0000, true),
        (0x312A, true, 0, 0xFFFF_FFFF, 0, true),
        (0x312A, false, 5, 3, 2, false),
        (0x312B, false, 0x8000_0000, 1, 0x7FFF_FFFF, true),
        (0x612A, true, 0, 0, 0xFFFF_FFFF, true),
        (0x612A, false, 9, 0, 0, false),
        (0x212C, false, 0x1122_3344, 0x5566_3377, 0x1122_3344, true),
        (0x212C, true, 0x1122_3344, 0x5566_7788, 0x1122_3344, false),
        (0x212D, false, 0x1122_3344, 0x5566_7788, 0x7788_1122, false),
        (0x6128, false, 0, 0x1122_3344, 0x1122_4433, false),
        (0x6129, false, 0, 0x1122_3344, 0x3344_1122, false),
        (0x612E, false, 0, 0x1122_3384, 0xFFFF_FF84, false),
        (0x4124, true, 0x8000_0001, 0, 3, true),
        (0x4125, true, 0x0000_0002, 0, 0x8000_0001, false),
        (0x4121, false, 0x8000_0001, 0, 0xC000_0000, true),
        (0x4110, false, 1, 0, 0, true),
    ] {
        let (cpu, _) = run(&[op], 1, |c, _| {
            c.r[1] = a;
            c.r[2] = b;
            c.set_sr(u32::from(t));
        });
        assert_eq!(
            (cpu.r[1], cpu.sr() & 1 != 0),
            (want, t2),
            "{op:04x} {a:x} {b:x}"
        );
    }
}

/// The manual's own example of an unsigned 32-by-16 division, and a signed one by 32 steps.
#[test]
fn the_divide_steps_divide() {
    // r1 / r0 with r0 << 16: shll16 r0, div0u, 16 x div1 r0,r1, rotcl r1, extu.w r1,r1
    let mut code = vec![0x4028, 0x0019];
    code.extend([0x3104; 16]);
    code.extend([0x4124, 0x611D]);
    for (a, b) in [(1_000_000u32, 321u32), (0x1234_5678, 0x7FFF), (99, 100)] {
        let (cpu, _) = run(&code, code.len(), |c, _| {
            c.r[1] = a;
            c.r[0] = b;
        });
        assert_eq!(cpu.r[1], a / b, "{a} / {b}");
    }
    // signed 32 / 32: r2:r1 / r0. mov r1,r3; rotcl r3; subc r2,r2; mov #0,r3; subc r3,r1; div0s r0,r2;
    // 32 x (rotcl r1, div1 r0,r2); rotcl r1; addc r3,r1
    let mut code = vec![0x6313, 0x4324, 0x322A, 0xE300, 0x313A, 0x2207];
    for _ in 0..32 {
        code.extend([0x4124, 0x3204]);
    }
    code.extend([0x4124, 0x313E]);
    for (a, b) in [(-1_000_000i32, 321i32), (77_777, -12), (-9, -2), (5, 7)] {
        let (cpu, _) = run(&code, code.len(), |c, _| {
            c.r[1] = a as u32;
            c.r[0] = b as u32;
        });
        assert_eq!(cpu.r[1] as i32, a / b, "{a} / {b}");
    }
}

#[test]
fn multiplications_and_accumulation() {
    let mul = |op: u16, a: u32, b: u32| {
        let (c, _) = run(&[op], 1, |c, _| {
            c.r[1] = a;
            c.r[2] = b;
        });
        u64::from(c.mach) << 32 | u64::from(c.macl)
    };
    assert_eq!(mul(0x3125, !0, !0), 0xFFFF_FFFE_0000_0001);
    assert_eq!(mul(0x312D, !0, 5), -5i64 as u64);
    assert_eq!(mul(0x212E, 0xFFFF, 0xFFFF), 0xFFFE_0001);
    assert_eq!(mul(0x212F, 0xFFFF, 3), 0xFFFF_FFFD);
    assert_eq!(mul(0x0127, 0x1_0001, 0x1_0001), 0x2_0001);
    // mac.w @r2+,@r1+ and mac.l, with and without saturation
    let mac = |op: u16, s: bool, mach: u32, macl: u32, a: u32, b: u32| {
        let (c, _) = run(&[op], 1, |c, r| {
            c.set_sr(u32::from(s) << 1);
            (c.mach, c.macl) = (mach, macl);
            (c.r[1], c.r[2]) = (0x4000, 0x4100);
            r.set(0x4000, a);
            r.set(0x4100, b);
        });
        assert_eq!(c.r[1] - 0x4000, c.r[2] - 0x4100);
        (c.mach, c.macl)
    };
    let w = |v: i16| u32::from(v as u16) << 16;
    assert_eq!(mac(0x412F, false, 0, !0, w(2), w(3)), (1, 5));
    assert_eq!(mac(0x412F, false, 0, 0, w(-2), w(3)), (!0, -6i32 as u32));
    assert_eq!(
        mac(0x412F, true, 0, 0x7FFF_FFF0, w(0x100), w(0x100)),
        (1, 0x7FFF_FFFF)
    );
    assert_eq!(
        mac(0x412F, true, 0, 0x8000_0010, w(-0x100), w(0x100)),
        (1, 0x8000_0000)
    );
    assert_eq!(mac(0x012F, false, 1, 2, !0, 5), (0, 0xFFFF_FFFD));
    assert_eq!(mac(0x012F, true, 0x7FFF, !0, 1, 1), (0x7FFF, !0));
    assert_eq!(mac(0x012F, true, 0xFFFF_8000, 0, !0, 1), (0xFFFF_8000, 0));
}

#[test]
fn loads_extend_their_sign_and_post_increment_keeps_the_loaded_value() {
    let (c, _) = run(&[0x6124, 0x6235, 0x6446], 3, |c, r| {
        r.set(0x4000, 0x8182_8384);
        (c.r[2], c.r[3], c.r[4]) = (0x4000, 0x4000, 0x4000);
    });
    assert_eq!((c.r[1], c.r[2], c.r[3]), (!0x7E, 0xFFFF_8182, 0x4002));
    assert_eq!(c.r[4], 0x8182_8384, "one register for both");
    let (c, _) = run(
        &[0x5121, 0x8421, 0xD100, 0x0009, 0x1111, 0x2222],
        3,
        |c, r| {
            r.set(0x4004, 7);
            r.set(0x4000, 0x00F0_0000);
            c.r[2] = 0x4000;
        },
    );
    assert_eq!((c.r[0], c.r[1]), (0xFFFF_FFF0, 0x1111_2222));
}

#[test]
fn a_delayed_branch_runs_its_slot_first_and_pc_there_is_the_targets() {
    // bra +4; mova @(0,pc),r0 in the slot: the address is the target + 2, rounded down
    let (c, _) = run(&[0xA002, 0xC700, 9, 9, 9], 1, |_, _| {});
    assert_eq!((c.pc, c.r[0]), (CODE + 8, CODE + 8));
    // bsr, rts
    let (c, _) = run(&[0xB002, 0xE105, 9, 9, 0x000B, 0xE206], 2, |_, _| {});
    assert_eq!((c.pc, c.pr, c.r[1], c.r[2]), (CODE + 4, CODE + 4, 5, 6));
    // bt/s not taken runs on, bf/s taken; bt taken has no slot
    let (c, _) = run(&[0x8D05, 0xE101, 0x8F02, 0xE202, 0xE301], 3, |c, _| {
        c.set_sr(0xF0)
    });
    assert_eq!((c.pc, c.r[1], c.r[2], c.r[3]), (CODE + 12, 1, 2, 0));
    let (c, _) = run(&[0x8902, 0xE101], 1, |c, _| c.set_sr(1));
    assert_eq!((c.pc, c.r[1]), (CODE + 8, 0));
}

#[test]
fn exceptions_stack_sr_and_the_right_pc() {
    let stacked = |code: &[u16], set: fn(&mut Cpu, &mut Ram)| {
        let (c, r) = run(code, 1, set);
        assert_eq!(c.r[15], STACK - 8);
        (c.pc, r.long(STACK as usize - 8), r.long(STACK as usize - 4))
    };
    assert_eq!(stacked(&[0xFFFF], |_, _| {}), (0x1040, CODE, 0xF0));
    assert_eq!(
        stacked(&[0xA010, 0xFFFF], |_, _| {}),
        (0x1060, CODE + 0x24, 0xF0)
    );
    assert_eq!(
        stacked(&[0xA010, 0xA000], |_, _| {}),
        (0x1060, CODE + 0x24, 0xF0)
    );
    assert_eq!(
        stacked(&[0x6122], |c, _| c.r[2] = 0x4001),
        (0x1090, CODE + 2, 0xF0)
    );
    assert_eq!(
        stacked(&[0xC322], |_, _| {}),
        (0x1000 + 0x220, CODE + 2, 0xF0)
    );
}

#[test]
fn an_interrupt_waits_for_the_mask_and_for_the_instruction_after_ldc() {
    // ldc r1,sr; nop; nop
    let (mut c, mut r) = machine(&[0x410E, 9, 9]);
    r.irl = 10;
    c.r[1] = 0x90;
    c.step(&mut r);
    c.step(&mut r);
    assert_eq!(c.pc, CODE + 4);
    c.step(&mut r);
    assert_eq!(c.pc, 0x1000 + 0x10 * 69, "level 10 has the auto-vector 69");
    assert_eq!(c.sr(), 0xA0);
    // rte brings both back
    r.bytes[c.pc as usize..][..4].copy_from_slice(&[0, 0x2B, 0, 9]);
    r.irl = 0;
    c.step(&mut r);
    assert_eq!((c.pc, c.sr(), c.r[15]), (CODE + 4, 0x90, STACK));
}

#[test]
fn sleep_ends_with_an_interrupt() {
    let (mut c, mut r) = machine(&[0x001B, 9]);
    c.set_sr(0);
    c.run_until(&mut r, 1000);
    assert!(c.sleeping && c.t == 1000);
    r.irl = 6;
    c.step(&mut r);
    assert!(!c.sleeping);
    assert_eq!(r.long(STACK as usize - 8), CODE + 2);
}

#[test]
fn the_cache_answers_after_the_first_access_and_cache_through_does_not() {
    // mov.l @r2,r1 twice; then through the cache
    let (mut c, mut r) = machine(&[0x6122, 0x6122, 0x6132]);
    c.r[2] = 0x4000;
    c.r[3] = 0x2000_4000;
    r.set(0x4000, 5);
    let ccr = |c: &mut Cpu, r: &mut Ram, v: u32| {
        // mov.b r0,@r4 by hand
        c.r[0] = v;
        c.r[4] = 0xFFFF_FE92;
        let pc = c.pc;
        r.bytes[0x3000..0x3002].copy_from_slice(&[0x24, 0x00]);
        c.jump(0x2000_3000);
        c.step(r);
        c.jump(pc);
    };
    ccr(&mut c, &mut r, 0x11);
    c.step(&mut r);
    r.set(0x4000, 6);
    r.log.clear();
    c.step(&mut r);
    assert!(
        r.log.is_empty(),
        "code and data are both in the cache: {:x?}",
        r.log
    );
    assert_eq!(c.r[1], 5);
    assert_eq!(c.peek_cached(0x4003), Some(5));
    assert_eq!(c.peek_cached(0x2000_4003), None, "the bus knows");
    assert_eq!(c.peek_cached(0xFFFF_FE92), Some(1), "CCR");
    c.step(&mut r);
    assert_eq!(c.r[1], 6);
}

fn poke(c: &mut Cpu, r: &mut Ram, addr: u32, v: u32) {
    let (pc, r0, r4) = (c.pc, c.r[0], c.r[4]);
    (c.r[0], c.r[4]) = (v, addr);
    r.bytes[0x3000..0x3002].copy_from_slice(&[0x24, 0x02]);
    c.jump(0x3000);
    c.step(r);
    c.jump(pc);
    (c.r[0], c.r[4]) = (r0, r4);
}

#[test]
fn dma_moves_words_in_auto_request_and_interrupts_at_the_end() {
    let (mut c, mut r) = machine(&[9; 64]);
    for i in 0..8 {
        r.set(0x4000 + 4 * i, 0x0101_0101 * (i as u32 + 1));
    }
    r.wait = 2;
    poke(&mut c, &mut r, 0xFFFF_FF80, 0x4000);
    poke(&mut c, &mut r, 0xFFFF_FF84, 0x5000);
    poke(&mut c, &mut r, 0xFFFF_FF88, 16);
    poke(&mut c, &mut r, 0xFFFF_FFA0, 0x48);
    poke(&mut c, &mut r, 0xFFFF_FEE0, 0x8000_0700);
    poke(&mut c, &mut r, 0xFFFF_FFB0, 1);
    poke(&mut c, &mut r, 0xFFFF_FF8C, 0x5605);
    c.set_sr(0);
    let mut n = 0;
    while c.pc < 0x1000 && n < 100 {
        c.step(&mut r);
        n += 1;
    }
    assert_eq!(c.pc, 0x1000 + 0x480);
    assert!(n > 5, "it shares the bus with the CPU: {n}");
    assert_eq!(r.bytes[0x4000..0x4020], r.bytes[0x5000..0x5020]);
}

#[test]
fn dma_by_request_moves_one_unit_for_each() {
    let (mut c, mut r) = machine(&[9; 64]);
    r.set(0x4000, 0xAAAA_BBBB);
    poke(&mut c, &mut r, 0xFFFF_FF80, 0x4000);
    poke(&mut c, &mut r, 0xFFFF_FF84, 0x5000);
    poke(&mut c, &mut r, 0xFFFF_FF88, 100);
    poke(&mut c, &mut r, 0xFFFF_FFB0, 1);
    poke(&mut c, &mut r, 0xFFFF_FF8C, 0x44E1);
    for _ in 0..5 {
        c.step(&mut r);
    }
    r.dreq = 2;
    for _ in 0..20 {
        c.step(&mut r);
    }
    assert_eq!(r.long(0x5000), 0xAAAA_AAAA, "a fixed source, read twice");
    assert_eq!(r.long(0x5004), 0);
}

#[test]
fn sixteen_byte_dma_and_a_misaligned_address() {
    let (mut c, mut r) = machine(&[9; 64]);
    for i in 0..8 {
        r.set(0x4000 + 4 * i, i as u32 + 1);
    }
    poke(&mut c, &mut r, 0xFFFF_FF80, 0x4000);
    poke(&mut c, &mut r, 0xFFFF_FF84, 0x5000);
    poke(&mut c, &mut r, 0xFFFF_FF88, 8);
    poke(&mut c, &mut r, 0xFFFF_FFB0, 1);
    poke(&mut c, &mut r, 0xFFFF_FF8C, 0x5E11);
    c.step(&mut r);
    c.step(&mut r);
    assert_eq!(r.bytes[0x4000..0x4020], r.bytes[0x5000..0x5020]);
    let (mut c, mut r) = machine(&[9; 64]);
    poke(&mut c, &mut r, 0xFFFF_FF80, 0x4001);
    poke(&mut c, &mut r, 0xFFFF_FF88, 8);
    poke(&mut c, &mut r, 0xFFFF_FFB0, 1);
    poke(&mut c, &mut r, 0xFFFF_FF8C, 0x5601);
    c.step(&mut r);
    assert_eq!(c.pc, 0x10A0, "the DMA address error's vector is 10");
}

#[test]
fn cycles_of_simple_code() {
    let cycles = |code: &[u16], steps: usize| {
        let (mut c, mut r) = machine(code);
        let t = c.t;
        for _ in 0..steps {
            c.step(&mut r);
        }
        c.t - t
    };
    assert_eq!(cycles(&[9, 9, 9, 9], 4), 4);
    assert_eq!(cycles(&[0xA000, 9], 1), 3, "bra 2, its slot 1");
    assert_eq!(cycles(&[0x8BFE], 1), 3, "bf taken");
    assert_eq!(cycles(&[0x6122, 0x7101], 2), 3, "a load and its use");
    assert_eq!(cycles(&[0x6122, 0x7301], 2), 2);
    assert_eq!(cycles(&[0x212F, 0x011A], 2), 3, "muls.w, sts macl");
}

#[test]
fn a_saved_state_goes_on_the_same_way_and_damage_does_not_panic() {
    // counts and stores: mov.l r1,@r2 / add #1,r1 / bra -4 / add #4,r2
    let code = [0x2212u16, 0x7101, 0xAFFC, 0x7201];
    let (mut c, mut r) = machine(&code);
    c.r[2] = 0x4000;
    poke(&mut c, &mut r, 0xFFFF_FE90, 0x11 << 8);
    for _ in 0..50 {
        c.step(&mut r);
    }
    let cfg = bincode::config::standard();
    let bytes = bincode::serde::encode_to_vec(&c, cfg).unwrap();
    let (mut d, _): (Cpu, usize) = bincode::serde::decode_from_slice(&bytes, cfg).unwrap();
    assert!(d.is_consistent());
    for _ in 0..50 {
        c.step(&mut r);
        d.step(&mut r);
    }
    assert_eq!((c.r, c.pc, c.t), (d.r, d.pc, d.t));
    for i in (0..bytes.len()).step_by(7) {
        let mut b = bytes.clone();
        b[i] ^= 0x5A;
        if let Ok((mut d, _)) = bincode::serde::decode_from_slice::<Cpu, _>(&b, cfg)
            && d.is_consistent()
        {
            for _ in 0..20 {
                d.step(&mut r);
            }
        }
    }
}

/// A machine that lets the CPU go through delay loops at once.
struct Alone(Ram);

impl Bus for Alone {
    fn read(&mut self, addr: u32, size: Size, now: u64) -> (u32, u64) {
        self.0.read(addr, size, now)
    }
    fn write(&mut self, addr: u32, size: Size, value: u32, now: u64) -> u64 {
        self.0.write(addr, size, value, now)
    }
    fn alone_until(&mut self) -> u64 {
        5000
    }
}

#[test]
fn a_delay_loop_taken_at_once_ends_like_one_that_is_run() {
    // mov.b r0,@r4 (the cache on); [nop;] dt r1; bf loop; add #1,r2; bra self; nop
    for (count, pad) in [
        (1u32, 0),
        (2, 0),
        (700, 0),
        (700, 1),
        (700, 2),
        (90_000, 1),
        (0, 0),
    ] {
        let mut code = vec![0x2400];
        code.extend(vec![0x0009; pad]);
        code.extend([0x4110, 0x8BFD - pad as u16, 0x7201, 0xAFFE, 0x0009]);
        let start = || {
            let (mut c, r) = machine(&code);
            (c.r[0], c.r[1], c.r[4]) = (1, count, 0xFFFF_FE92);
            (c, r)
        };
        let ((mut a, mut plain), (mut b, ram)) = (start(), start());
        let mut quick = Alone(ram);
        for until in [5000, 6000] {
            a.run_until(&mut plain, until);
            b.run_until(&mut quick, until);
            // the step at once may stop at another instruction of the loop: both go on to its start
            for _ in 0..8 {
                if a.t < b.t {
                    a.step(&mut plain);
                } else if b.t < a.t {
                    b.step(&mut quick);
                }
            }
            assert_eq!(
                (a.t, a.pc, a.r, a.sr()),
                (b.t, b.pc, b.r, b.sr()),
                "{count} {pad} {until}"
            );
        }
    }
}
