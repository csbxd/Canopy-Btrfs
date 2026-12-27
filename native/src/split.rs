// SPDX-License-Identifier: GPL-2.0-only
//! A single measured RMX3701 profile, in bytes. This module does no I/O.
//! A layout describes ownership only: no DM commands or resize requests.
use serde_json::{Value, json};
use std::ops::Range;

pub const GIB: u64 = 1 << 30;
pub const BLOCK: u64 = 4096;
pub const SECTION: u64 = 512 * BLOCK;
pub const START: u64 = 29_005_664 * 512;
pub const SIZE: u64 = 1_962_666_104 * 512;
pub const STAT_BLOCKS: u64 = SIZE / BLOCK - 512;
pub const END: u64 = START + SIZE;
pub const TAIL: u64 = END % SECTION;
pub const PROFILE: &str = "RMX3701_16.0.5.1310(EX01)";
pub const RESERVE: u64 = 32 * GIB; // Product margin; never a claim of shrinkability.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Layout {
    chunks: u64,
}
impl Layout {
    /// Zero is the existing unsplit configuration. Never a deletion proposal.
    pub fn new(chunks: u64) -> Option<Self> {
        (chunks <= (SIZE - TAIL - RESERVE) / GIB).then_some(Self { chunks })
    }

    pub fn btrfs_bytes(self) -> u64 {
        self.chunks * GIB
    }
    pub fn f2fs_bytes(self) -> u64 {
        SIZE - self.btrfs_bytes() - if self.chunks > 0 { TAIL } else { 0 }
    }
    /// Physical byte range of logical Btrfs chunk i. Order *inside* a chunk
    /// stays forward. Appending lower physical chunks preserves logical offsets.
    pub fn physical_chunk(self, i: u64) -> Option<Range<u64>> {
        if i >= self.chunks {
            return None;
        }
        let end = END - TAIL - i * GIB;
        Some(end - GIB..end)
    }
    /// Model this kernel's whole-section arithmetic on the ORIGINAL superblock.
    /// A post-maintenance observation is still mandatory, including on regrowth.
    pub fn projected_f2fs(self) -> u64 {
        SIZE - (SIZE - self.f2fs_bytes()).div_ceil(SECTION) * SECTION
    }
    /// Includes a further allowance for the difference between the aligned
    /// input and the whole-section result used by this 5.10 kernel.
    fn budget(self, available: u64) -> u64 {
        let loss = SIZE - self.projected_f2fs();
        available.saturating_sub(loss + if loss == 0 { 0 } else { SIZE % SECTION })
    }
}

/// Numbers are from statfs on the unmodified Android data filesystem.
/// A profile match permits a *preview*, never authority to change storage.
pub fn preview(block_size: u64, blocks: u64, free: u64, available: u64) -> Option<Value> {
    if block_size != BLOCK || blocks != STAT_BLOCKS || free > blocks || available > free {
        return None;
    }
    let available = available * BLOCK;
    let rows: Vec<_> = (0..)
        .map_while(Layout::new)
        .take_while(|layout| layout.chunks == 0 || layout.budget(available) >= RESERVE)
        .map(|layout| [layout.f2fs_bytes(), layout.budget(available)])
        .collect();
    Some(json!({
        "mode": "preview-only",
        "profile": PROFILE,
        "physicalBytes": SIZE,
        "usedBytes": (blocks - free) * BLOCK,
        "availableBytes": available,
        "reserveBytes": RESERVE,
        "tailBytes": TAIL,
        "stepBytes": GIB,
        "rows": rows
    }))
}

/// Infer a possible split from F2FS size for the unprivileged UI. The
/// controller must independently validate the active boot record and pool.
pub fn device_preview(block_size: u64, blocks: u64, free: u64, available: u64) -> Option<Value> {
    if blocks == STAT_BLOCKS {
        return preview(block_size, blocks, free, available);
    }
    if block_size != BLOCK || free > blocks || available > free {
        return None;
    }
    let loss = STAT_BLOCKS.checked_sub(blocks)?.checked_mul(BLOCK)?;
    let active = loss.checked_sub(SECTION)? / GIB;
    if active == 0
        || active > u64::from(crate::extent_record::MAX_GIB)
        || Layout::new(active)?.projected_f2fs() / BLOCK != blocks + 512
    {
        return None;
    }
    let now = available * BLOCK;
    let rows = (0..=u64::from(crate::extent_record::MAX_GIB))
        .map_while(Layout::new)
        .map(|x| {
            let left = if x.chunks <= active {
                now + (active - x.chunks) * GIB
            } else {
                now.saturating_sub((x.chunks - active) * GIB + SIZE % SECTION)
            };
            (x.chunks, [x.f2fs_bytes(), left])
        })
        .take_while(|(k, row)| *k <= active || row[1] >= RESERVE)
        .map(|(_, row)| row)
        .collect::<Vec<_>>();
    Some(
        json!({"mode":"measured-prefix","profile":PROFILE,"activeGiB":active,"physicalBytes":SIZE,
        "usedBytes":(blocks-free)*BLOCK,"availableBytes":now,"reserveBytes":RESERVE,
        "tailBytes":TAIL,"stepBytes":GIB,"rows":rows}),
    )
}
#[test]
fn preview_detects_only_exact_prefixes() {
    for k in [1u64, 64, 255, 256, 257, 883] {
        let blocks = Layout::new(k).unwrap().projected_f2fs() / BLOCK - 512;
        let x = device_preview(BLOCK, blocks, blocks, blocks).unwrap();
        assert_eq!(x["activeGiB"], k);
        assert_eq!(x["rows"][k as usize][1], blocks * BLOCK);
        assert!(device_preview(BLOCK, blocks + 5, blocks, blocks).is_none());
        let low = device_preview(BLOCK, blocks, 100, 0).unwrap();
        assert_eq!(low["rows"].as_array().unwrap().len(), k as usize + 1);
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_layouts_are_disjoint_and_keep_existing_logical_offsets() {
        let largest = Layout::new((SIZE - TAIL - RESERVE) / GIB).unwrap();
        assert_eq!(largest.chunks, 903);
        assert!(Layout::new(largest.chunks + 1).is_none());
        assert!(Layout::new(u64::MAX).is_none());
        for k in 0..=largest.chunks {
            let x = Layout::new(k).unwrap();
            let mut p = if k == 0 { END } else { END - TAIL };
            for i in 0..k {
                let segment = x.physical_chunk(i).unwrap();
                assert_eq!(segment, largest.physical_chunk(i).unwrap());
                assert_eq!(segment.end, p);
                assert_eq!(segment.end - segment.start, GIB);
                assert_eq!(segment.start % SECTION, 0);
                p = segment.start;
            }
            assert_eq!(p, START + x.f2fs_bytes());
            assert!(x.physical_chunk(k).is_none());
            assert!(x.physical_chunk(u64::MAX).is_none());
            assert!(x.projected_f2fs() <= x.f2fs_bytes());
            assert_eq!(
                (x.f2fs_bytes() - x.projected_f2fs()) / BLOCK,
                if k == 0 { 0 } else { 5 }
            );
        }
    }

    #[test]
    fn observed_rounding_is_not_the_requested_size() {
        let x = Layout::new(256).unwrap();
        assert_eq!(SIZE % SECTION, 271 * BLOCK);
        assert_eq!(TAIL, 2_076_672);
        assert_eq!(x.f2fs_bytes(), 730_005_061_632);
        let aligned = x.f2fs_bytes() / SECTION * SECTION;
        let reported = SIZE - ((SIZE - aligned) / SECTION) * SECTION;
        assert_eq!(x.projected_f2fs(), reported);
        assert_eq!(reported - aligned, 271 * BLOCK);
        assert_eq!(reported / BLOCK, 178_223_887);
    }

    #[test]
    fn reject_foreign_stale_or_impossible_stats() {
        for inputs in [
            (512, STAT_BLOCKS, 0, 0),
            (BLOCK, STAT_BLOCKS - 1, 0, 0),
            (BLOCK, STAT_BLOCKS, 0, 1),
            (BLOCK, STAT_BLOCKS, u64::MAX, 1),
        ] {
            assert!(preview(inputs.0, inputs.1, inputs.2, inputs.3).is_none());
        }
    }

    #[test]
    fn margin_uses_available_not_free_and_is_inclusive() {
        let p = |available| preview(BLOCK, STAT_BLOCKS, STAT_BLOCKS, available).unwrap();
        let n = |available| p(available)["rows"].as_array().unwrap().len();
        let min =
            (SIZE - Layout::new(1).unwrap().projected_f2fs() + SIZE % SECTION + RESERVE) / BLOCK;
        assert_eq!(n(0), 1);
        assert_eq!(n(min - 1), 1);
        assert_eq!(n(min), 2);
        assert_eq!(p(min)["rows"][1][1], RESERVE);
        let observed = preview(BLOCK, STAT_BLOCKS, 240_002_380, 239_969_612).unwrap();
        assert_eq!(observed["rows"].as_array().unwrap().len(), 884);
        assert_eq!(observed["rows"][0][0], SIZE);
        assert_eq!(observed["rows"][0][1], 239_969_612 * BLOCK);
        assert_eq!(observed["rows"][256][0], 730_005_061_632u64);
    }
}
