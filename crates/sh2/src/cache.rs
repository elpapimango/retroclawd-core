//! The 4 KB cache (section 8): 64 entries of four 16-byte ways, write-through, no allocation on writes.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub(crate) const CCR_CE: u8 = 0x01;
pub(crate) const CCR_ID: u8 = 0x02;
pub(crate) const CCR_OD: u8 = 0x04;
const CCR_TW: u8 = 0x08;
const CCR_CP: u8 = 0x10;

const VALID: u32 = 1 << 31;
const TAG: u32 = 0x1FFF_FC00;

/// Arrays longer than serde's own limit, saved as sequences; a sequence of another length is refused.
mod boxed {
    use super::{Deserialize, Deserializer, Serialize, Serializer};

    #[allow(clippy::borrowed_box)] // serde hands over the field as it is
    pub fn serialize<S: Serializer, T: Serialize, const N: usize>(
        v: &Box<[T; N]>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        v.as_slice().serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>, T: Deserialize<'de>, const N: usize>(
        d: D,
    ) -> Result<Box<[T; N]>, D::Error> {
        let v = Vec::<T>::deserialize(d)?;
        v.into_boxed_slice()
            .try_into()
            .map_err(|_| serde::de::Error::custom("wrong length of a cache array"))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Cache {
    pub ccr: u8,
    /// Per entry and way: the address bits 28-10 in place, and `VALID`.
    #[serde(with = "boxed")]
    tags: Box<[[u32; 4]; 64]>,
    #[serde(with = "boxed")]
    lru: Box<[u8; 64]>,
    /// Longwords, by way (256 each), entry (4 each) and place in the line.
    #[serde(with = "boxed")]
    data: Box<[u32; 1024]>,
}

/// Table 8.3: the way was used last.
fn touched(lru: u8, way: usize) -> u8 {
    const SET: [u8; 4] = [0, 0b10_0000, 0b01_0100, 0b00_1011];
    const KEEP: [u8; 4] = [0b00_0111, 0b11_1001, 0b11_1110, 0b11_1111];
    (lru | SET[way & 3]) & KEEP[way & 3]
}

/// Table 8.4: the way to replace.
fn oldest(lru: u8, two_way: bool) -> usize {
    if two_way {
        return if lru & 1 != 0 { 2 } else { 3 };
    }
    if lru & 0b11_1000 == 0b11_1000 {
        0
    } else if lru & 0b10_0110 == 0b00_0110 {
        1
    } else if lru & 0b01_0101 == 0b00_0001 {
        2
    } else {
        3
    }
}

impl Cache {
    pub fn new() -> Self {
        Self {
            ccr: 0,
            tags: Box::new([[0; 4]; 64]),
            lru: Box::new([0; 64]),
            data: Box::new([0; 1024]),
        }
    }

    pub fn enabled(&self) -> bool {
        self.ccr & CCR_CE != 0
    }

    #[inline]
    fn entry(addr: u32) -> usize {
        (addr >> 4 & 63) as usize
    }

    #[inline]
    fn slot(way: usize, addr: u32) -> usize {
        way << 8 | (addr >> 2 & 0xFF) as usize
    }

    #[inline]
    fn find(&self, addr: u32) -> Option<usize> {
        let tag = addr & TAG | VALID;
        let tags = &self.tags[Self::entry(addr)];
        // no branches: which way holds the line is as good as random
        let is = |w: usize| usize::from(tags[w] == tag);
        let way = is(1) | (is(2) << 1) | (is(3) * 3);
        if tags[way] == tag {
            return Some(way);
        }
        // the same line in two ways, which only a program that writes the tags itself can do
        tags.iter().position(|&t| t == tag)
    }

    /// The longword that holds `addr`, if it is in the cache.
    #[inline]
    pub fn read(&mut self, addr: u32) -> Option<u32> {
        let way = self.find(addr)?;
        let e = Self::entry(addr);
        self.lru[e] = touched(self.lru[e], way);
        Some(self.data[Self::slot(way, addr)])
    }

    /// The same with no effect on the order of use.
    pub fn peek(&self, addr: u32) -> Option<u32> {
        self.enabled()
            .then(|| self.find(addr))
            .flatten()
            .map(|way| self.data[Self::slot(way, addr)])
    }

    /// Puts the line that holds `addr` into the cache.
    pub fn fill(&mut self, addr: u32, line: [u32; 4]) {
        let e = Self::entry(addr);
        let way = oldest(self.lru[e], self.ccr & CCR_TW != 0);
        self.tags[e][way] = addr & TAG | VALID;
        self.lru[e] = touched(self.lru[e], way);
        let at = way << 8 | e << 2;
        self.data[at..at + 4].copy_from_slice(&line);
    }

    /// A write reaches the line if it is in the cache (`mask` covers the bytes written).
    #[inline]
    pub fn write(&mut self, addr: u32, value: u32, mask: u32) {
        if let Some(way) = self.find(addr) {
            let e = Self::entry(addr);
            self.lru[e] = touched(self.lru[e], way);
            let d = &mut self.data[Self::slot(way, addr)];
            *d = *d & !mask | value & mask;
        }
    }

    pub fn write_ccr(&mut self, value: u8) {
        if value & CCR_CP != 0 {
            for t in self.tags.iter_mut().flatten() {
                *t &= !VALID;
            }
            self.lru.fill(0);
        }
        self.ccr = value & 0xCF;
    }

    /// Section 8.4.7: the line at `addr` leaves the cache.
    pub fn purge(&mut self, addr: u32) {
        let tag = addr & TAG | VALID;
        for t in &mut self.tags[Self::entry(addr)] {
            if *t == tag {
                *t &= !VALID;
            }
        }
    }

    /// Section 8.4.9: the way is the one CCR names.
    pub fn read_address_array(&self, addr: u32) -> u32 {
        let e = Self::entry(addr);
        let tag = self.tags[e][usize::from(self.ccr >> 6)];
        tag & TAG | u32::from(self.lru[e]) << 4 | u32::from(tag & VALID != 0) << 2
    }

    pub fn write_address_array(&mut self, addr: u32, value: u32) {
        let e = Self::entry(addr);
        let valid = if addr & 4 != 0 { VALID } else { 0 };
        self.tags[e][usize::from(self.ccr >> 6)] = addr & TAG | valid;
        self.lru[e] = (value >> 4 & 0x3F) as u8;
    }

    /// Section 8.4.8.
    pub fn read_data_array(&self, addr: u32) -> u32 {
        self.data[(addr >> 2 & 0x3FF) as usize]
    }

    pub fn write_data_array(&mut self, addr: u32, value: u32, mask: u32) {
        let d = &mut self.data[(addr >> 2 & 0x3FF) as usize];
        *d = *d & !mask | value & mask;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn after_a_purge_the_ways_fill_from_three_down_and_then_the_oldest_goes() {
        let mut c = Cache::new();
        c.write_ccr(CCR_CP | CCR_CE);
        for i in 0..4u32 {
            c.fill(i * 0x400, [i; 4]);
        }
        for i in 0..4u32 {
            c.ccr = CCR_CE | ((3 - i) as u8) << 6;
            assert_eq!(c.read_address_array(0) & TAG, i * 0x400, "way {}", 3 - i);
        }
        assert_eq!(
            c.read(0),
            Some(0),
            "using the first line makes it the newest"
        );
        c.fill(0x1000, [9; 4]);
        assert_eq!(c.read(0x400), None, "the second line was the oldest");
        assert_eq!((c.read(0), c.read(0x1000)), (Some(0), Some(9)));
    }

    #[test]
    fn two_way_mode_replaces_ways_two_and_three_only() {
        let mut c = Cache::new();
        c.write_ccr(CCR_CP | CCR_CE | CCR_TW);
        c.write_data_array(0, 0x1234_5678, !0);
        for i in 0..5u32 {
            c.fill(i * 0x400, [i; 4]);
        }
        assert_eq!(c.read_data_array(0), 0x1234_5678);
        assert_eq!(
            (c.read(0x1000), c.read(0xC00), c.read(0x800)),
            (Some(4), Some(3), None)
        );
    }

    #[test]
    fn a_write_changes_a_line_that_is_present_and_allocates_none() {
        let mut c = Cache::new();
        c.write_ccr(CCR_CE);
        c.write(0x40, 0xFFFF_FFFF, 0xFF);
        assert_eq!(c.read(0x40), None);
        c.fill(0x40, [0x1111_1111; 4]);
        c.write(0x44, 0xAABB_CCDD, 0x0000_FF00);
        assert_eq!(c.read(0x44), Some(0x1111_CC11));
        c.purge(0x4C);
        assert_eq!(c.read(0x44), None);
    }
}
