//! The 68000 and 68008 text of the disassembler, for every first word, as it was when the 68000 engine was a crate of
//! its own. Debuggers and `rcasm` listings show it.

use m68k::Model;

fn digest(text_of: impl Fn(&[u8]) -> (String, usize)) -> u64 {
    let mut digest = 0xCBF2_9CE4_8422_2325u64;
    let mut mix = |byte: u8| digest = (digest ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3);
    for first in 0..=0xFFFFu16 {
        let words = [first, 0x1234, 0x5678, 0x9ABC, 0xDEF0];
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_be_bytes()).collect();
        let (text, length) = text_of(&bytes);
        text.bytes().for_each(&mut mix);
        mix(0);
        mix(length as u8);
    }
    digest
}

#[test]
fn every_68000_word_reads_as_it_did() {
    for model in [Model::M68000, Model::M68008] {
        let got = digest(|b| m68k::disassemble::disassemble(b, 0x1000, model));
        assert_eq!(got, 0xc2d6_0f0e_8ef3_8eb3, "{model:?} {got:#018x}");
    }
}
