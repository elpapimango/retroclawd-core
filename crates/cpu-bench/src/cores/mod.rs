//! One module per core: its programs and its `Subject`. The 8 and 16-bit cores run over the same 64 KiB of flat RAM.

pub mod gsu;
pub mod huc6280;
pub mod m68000;
pub mod mos6502;
pub mod sh2;
pub mod sm83;
pub mod spc700;
pub mod v30;
pub mod w65c816;
pub mod z80;

/// 64 KiB of RAM and nothing else.
pub(crate) struct Flat(pub Page);

/// The RAM is part of the core's one allocation and page-aligned, so where it lies relative to the CPU's state is the same in
/// every run (the host's cache is sensitive to that).
#[repr(C, align(4096))]
pub(crate) struct Page(pub [u8; 0x1_0000]);

impl Flat {
    /// RAM holding `code` at `start` and the bytes 0-255 at `source` (what the memory programs copy).
    pub fn new(start: u16, code: &[u8], source: u16) -> Self {
        let mut page = Page([0; 0x1_0000]);
        let m = &mut page.0;
        for i in 0..0x100 {
            m[usize::from(source) + i] = i as u8;
        }
        let start = usize::from(start);
        m[start..start + code.len()].copy_from_slice(code);
        Flat(page)
    }

    /// `n` little-endian bytes at `addr`.
    pub fn le(&self, addr: usize, n: usize) -> u32 {
        (0..n)
            .rev()
            .fold(0, |v, i| v << 8 | u32::from(self.0.0[addr + i]))
    }
}
