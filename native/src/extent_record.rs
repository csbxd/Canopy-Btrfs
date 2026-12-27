// SPDX-License-Identifier: GPL-2.0-only
//! On-media geometry record for one RMX3701 profile. The three copies live
//! in the excluded alignment gap inside the original userdata, never in GPT.
//! Encoding and validation only. The caller must prove actual donor shrink,
//! verify filesystem identities, and hold exclusive control across handoff.
use crate::split::{Layout, SIZE, START, TAIL};

pub const END_DISTANCES: [u64; 3] = [512 * 512, 2048 * 512, 3584 * 512];
pub const MAGIC: &[u8; 16] = b"CanopyDualRMX01!";
pub const MAX_GIB: u32 = 883;
pub const RECORD_SIZE: usize = 64;
pub type Bytes = [u8; RECORD_SIZE];

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub struct Boundary {
    pub sequence: u64,
    pub previous: u32,
    pub active: u32,
}
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum Vote {
    Original,
    Selected(Boundary, bool),
    Conflict,
}

pub fn crc32(bytes: &[u8]) -> u32 {
    let mut value = !0u32;
    for b in bytes {
        value ^= u32::from(*b);
        for _ in 0..8 {
            value = (value >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(value & 1));
        }
    }
    !value
}

impl Boundary {
    pub fn first() -> Self {
        Self {
            sequence: 1,
            previous: 0,
            active: 256,
        }
    }
    pub fn successor(self, n: u32) -> Option<Self> {
        let b = Self {
            sequence: self.sequence.checked_add(1)?,
            previous: self.active,
            active: n,
        };
        b.encode().map(|_| b)
    }
    pub fn encode(self) -> Option<Bytes> {
        if self.sequence == 0
            || self.active == 0
            || self.active > MAX_GIB
            || self.previous > MAX_GIB
            || (if self.sequence == 1 {
                self != Self::first()
            } else {
                self.previous == 0
            })
        {
            return None;
        }
        let front = Layout::new(u64::from(self.active))?.f2fs_bytes();
        let mut out = [0u8; RECORD_SIZE];
        out[..16].copy_from_slice(MAGIC);
        out[16..24].copy_from_slice(&self.sequence.to_le_bytes());
        out[24..32].copy_from_slice(&(START / 512).to_le_bytes());
        out[32..40].copy_from_slice(&(SIZE / 512).to_le_bytes());
        out[40..44].copy_from_slice(&self.previous.to_le_bytes());
        out[44..48].copy_from_slice(&self.active.to_le_bytes());
        out[48..56].copy_from_slice(&(front / 512).to_le_bytes());
        out[56..60].copy_from_slice(&1u32.to_le_bytes());
        let crc = crc32(&out[..60]);
        out[60..].copy_from_slice(&crc.to_le_bytes());
        Some(out)
    }
    pub fn decode(bytes: &Bytes) -> Option<Self> {
        let row = Self {
            sequence: u64::from_le_bytes(bytes[16..24].try_into().ok()?),
            previous: u32::from_le_bytes(bytes[40..44].try_into().ok()?),
            active: u32::from_le_bytes(bytes[44..48].try_into().ok()?),
        };
        (row.encode()? == *bytes).then_some(row)
    }
}
pub fn vote(records: &[Bytes; 3]) -> Vote {
    if records.iter().all(|row| !row.starts_with(MAGIC)) {
        return Vote::Original;
    }
    let votes = records
        .iter()
        .filter_map(Boundary::decode)
        .collect::<Vec<_>>();
    for v in &votes {
        let n = votes.iter().filter(|t| *t == v).count();
        if n >= 2 || (votes.len() == 1 && *v == Boundary::first()) {
            return Vote::Selected(*v, n == 3);
        }
    }
    Vote::Conflict
}

pub fn locations(bytes: u64) -> Option<[u64; 3]> {
    if bytes != SIZE
        && !(bytes >= TAIL
            && (bytes - TAIL).is_multiple_of(1 << 30)
            && (1..=u64::from(MAX_GIB)).contains(&((bytes - TAIL) >> 30)))
    {
        return None;
    }
    Some(END_DISTANCES.map(|distance| bytes - distance))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compatible_crc_and_offsets() {
        assert_eq!(crc32(b"123456789"), 0xcbf43926);
        let original = locations(SIZE).unwrap();
        for n in 1..=MAX_GIB {
            let layout = Layout::new(n.into()).unwrap();
            let offsets = locations(SIZE - layout.f2fs_bytes()).unwrap();
            for (a, b) in original.into_iter().zip(offsets) {
                assert_eq!(a, layout.f2fs_bytes() + b);
                assert!(b >= layout.btrfs_bytes() && a + 4096 <= SIZE && a % 4096 == 0);
            }
        }
        assert!(locations(u64::MAX).is_none());
    }
    #[test]
    fn malformed_and_partially_replaced() {
        let a = Boundary::first();
        let b = a.successor(255).unwrap();
        let c = b.successor(257).unwrap();
        assert!(a.successor(0).is_none() && a.successor(884).is_none());
        let aa = a.encode().unwrap();
        let bb = b.encode().unwrap();
        let cc = c.encode().unwrap();
        let none = [0u8; RECORD_SIZE];
        assert_eq!(vote(&[none; 3]), Vote::Original);
        assert_eq!(vote(&[aa, none, none]), Vote::Selected(a, false));
        assert_eq!(vote(&[bb, aa, aa]), Vote::Selected(a, false));
        assert_eq!(vote(&[bb, bb, aa]), Vote::Selected(b, false));
        assert_eq!(vote(&[bb, bb, bb]), Vote::Selected(b, true));
        assert_eq!(vote(&[aa, bb, cc]), Vote::Conflict);
        for off in 0..64 {
            let mut damaged = bb;
            damaged[off] ^= 0x40;
            assert!(Boundary::decode(&damaged).is_none());
            assert_eq!(vote(&[damaged, bb, bb]), Vote::Selected(b, false));
            assert_eq!(vote(&[damaged, bb, aa]), Vote::Conflict);
        }
    }
}

/// Only an untouched, strictly next-generation request can be discarded
/// automatically. The caller must prove both identities, current checkpoint
/// budgets and actual device sizes, independent of stored intentions.
pub fn untouched(
    active: Boundary,
    intended: Boundary,
    observed_front: u64,
    observed_back: u64,
    unanimous: bool,
) -> bool {
    if !unanimous
        || active.encode().is_none()
        || active.active == intended.active
        || active.successor(intended.active) != Some(intended)
    {
        return false;
    }
    let current = Layout::new(active.active.into()).unwrap();
    current.projected_f2fs() == observed_front && current.btrfs_bytes() == observed_back
}

#[test]
fn stale_preparations_never_authorize_reclamation_after_any_size_change() {
    let now = Boundary::first();
    let original = Layout::new(256).unwrap();
    let f = original.projected_f2fs();
    let b = original.btrfs_bytes();
    for n in [1, 128, 255, 257, 512, 883] {
        let intent = now.successor(n).unwrap();
        let other = Layout::new(n.into()).unwrap();
        assert!(untouched(now, intent, f, b, true));
        assert!(!untouched(now, intent, f, b, false));
        assert!(!untouched(now, intent, other.projected_f2fs(), b, true));
        assert!(!untouched(now, intent, f, other.btrfs_bytes(), true));
        assert!(!untouched(now, intent.successor(256).unwrap(), f, b, true));
        assert!(!untouched(now, intent, f - 4096, b, true));
    }
}
