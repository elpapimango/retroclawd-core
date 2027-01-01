//! `.cas` tape images: blocks of bytes, each behind an eight-byte marker at a multiple of eight that stands for the tone the
//! recorder hears. The facts behind it are TP1-TP4 in `machines/msx/docs/hardware-facts.md` of retroclawd.
#![forbid(unsafe_code)]

/// What stands in the file for a block's leading tone.
pub const MARKER: [u8; 8] = [0x1F, 0xA6, 0xDE, 0xBA, 0xCC, 0x13, 0x7D, 0x74];
/// The leading tones in cycles of the higher pitch: before a file's name and before its data.
const LONG_TONE: usize = 16_000;
const SHORT_TONE: usize = 4_000;

/// What the tape's signal does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pulse {
    /// Half a cycle of 2400 Hz.
    Short,
    /// Half a cycle of 1200 Hz.
    Long,
    /// A quarter of a second of nothing.
    Silence,
}

/// The blocks of an image. The bytes in front of the first marker belong to none.
pub fn blocks(image: &[u8]) -> Result<Vec<&[u8]>, String> {
    let starts: Vec<usize> = (0..image.len())
        .step_by(8)
        .filter(|at| image[*at..].starts_with(&MARKER))
        .collect();
    if starts.is_empty() {
        return Err("this is no MSX tape image: it has no block marker".to_string());
    }
    let ends = starts.iter().skip(1).copied().chain([image.len()]);
    Ok(starts
        .iter()
        .zip(ends)
        .map(|(s, e)| &image[s + MARKER.len()..e])
        .collect())
}

/// Whether a block is a file's name: ten times the same type byte, then six characters.
pub fn is_name(block: &[u8]) -> bool {
    block.len() >= 16
        && [0xD0, 0xD3, 0xEA].contains(&block[0])
        && block[..10].iter().all(|b| *b == block[0])
}

/// An image made of `blocks`, each padded to a multiple of eight with zeros.
pub fn image(blocks: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::new();
    for b in blocks {
        out.extend_from_slice(&MARKER);
        out.extend_from_slice(b);
        out.resize(out.len().next_multiple_of(8), 0);
    }
    out
}

/// The signal of an image at 1200 baud: a 0 is one cycle of 1200 Hz, a 1 two of 2400 Hz; a byte has a start bit 0, its bits
/// from the lowest, and two stop bits 1.
pub fn pulses(image: &[u8]) -> Result<Vec<Pulse>, String> {
    let mut out = Vec::new();
    for (i, block) in blocks(image)?.into_iter().enumerate() {
        let long = i == 0 || is_name(block);
        out.extend(
            [Pulse::Silence; 8]
                .into_iter()
                .take(if long { 8 } else { 4 }),
        );
        out.extend(std::iter::repeat_n(
            Pulse::Short,
            2 * if long { LONG_TONE } else { SHORT_TONE },
        ));
        for byte in block {
            let frame = u16::from(*byte) << 1 | 0x600;
            for bit in 0..11 {
                if frame >> bit & 1 != 0 {
                    out.extend([Pulse::Short; 4]);
                } else {
                    out.extend([Pulse::Long; 2]);
                }
            }
        }
    }
    out.push(Pulse::Silence);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_image_goes_into_blocks_and_back() {
        let mut name = vec![0xEA; 10];
        name.extend(b"HELLO ");
        let data = [1u8, 2, 3, 0x1A];
        let img = image(&[&name, &data]);
        assert_eq!(img.len(), 8 + 16 + 8 + 8);
        let b = blocks(&img).unwrap();
        assert_eq!(b[0], name);
        assert!(is_name(b[0]) && !is_name(b[1]));
        assert_eq!(b[1], [1, 2, 3, 0x1A, 0, 0, 0, 0]);
        assert!(blocks(&[0; 64]).is_err() && blocks(&[]).is_err() && blocks(&MARKER[..7]).is_err());
    }

    #[test]
    fn a_byte_is_eleven_bits_of_two_or_four_half_cycles() {
        let img = image(&[&[0x01, 0, 0, 0, 0, 0, 0, 0]]);
        let p = pulses(&img).unwrap();
        let first = 8 + 2 * LONG_TONE;
        assert!(
            p[..8].iter().all(|x| *x == Pulse::Silence)
                && p[8..first].iter().all(|x| *x == Pulse::Short)
        );
        use Pulse::{Long as L, Short as S};
        // start 0, then bit 0 = 1, seven zeros, two stops
        assert_eq!(p[first..first + 8], [L, L, S, S, S, S, L, L]);
        assert_eq!(p[first + 6 + 14..first + 6 + 14 + 8], [S; 8]);
    }
}
