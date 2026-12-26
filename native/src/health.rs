// SPDX-License-Identifier: GPL-2.0-only
//! Read-only filesystem telemetry. No device paths, label or FSID are exposed.
//! Absence of a counter means unknown, never zero.
use crate::sys::*;
use serde_json::{Value, json};
use std::io::Result;

const FS_INFO: u32 = 0x8400_941f;
const GET_DEV_STATS: u32 = 0xc408_9434;
const GET_ROOTREF: u32 = 0xd000_943d;
const NUM_ITEMS: usize = 4088;
const REFS_PER_PAGE: usize = 255;

impl Fd {
    pub fn health(&self) -> Result<Value> {
        let mut info = [0; 1024];
        // SAFETY: zeroed btrfs_ioctl_fs_info_args, no optional fields.
        unsafe { self.ioctl(FS_INFO, &mut info) }?;
        let devices = u64at(&info, 8);
        let stats = if devices == 1 {
            self.io_counters(u64at(&info, 0)).ok()
        } else {
            None
        };
        Ok(json!({
            "sectorSize":u32at(&info,36),"nodeSize":u32at(&info,32),"devices":devices,
            "deviceErrors":stats,"nestedSubvolumes":self.child_count().ok(),
        }))
    }
    fn io_counters(&self, id: u64) -> Result<Value> {
        let mut a = [0; 1032];
        put64(&mut a, 0, id);
        put64(&mut a, 8, 5);
        // SAFETY: GET_DEV_STATS takes 1032 bytes (not 1024). Flags at offset
        // 16 remain zero so that counter values are never reset.
        unsafe { self.ioctl(GET_DEV_STATS, &mut a) }?;
        if u64at(&a, 8) != 5 {
            return Err(bad("incomplete device statistics"));
        }
        Ok(
            json!({"write":u64at(&a,24),"read":u64at(&a,32),"flush":u64at(&a,40),
            "corruption":u64at(&a,48),"generation":u64at(&a,56)}),
        )
    }
    fn child_count(&self) -> Result<u64> {
        let mut min = 0;
        let mut total = 0;
        // Count only direct nested subvolumes. Their descendants are already
        // outside the parent snapshot. Bound work even if the tree is changing.
        for _ in 0..64 {
            let mut data = [0; 4096];
            put64(&mut data, 0, min);
            // SAFETY: btrfs_ioctl_get_subvol_rootref_args including alignment.
            let overflow = match unsafe { self.ioctl(GET_ROOTREF, &mut data) } {
                Ok(()) => false,
                Err(e) if e.raw_os_error() == Some(libc::EOVERFLOW) => true,
                Err(e) => return Err(e),
            };
            let n = data[NUM_ITEMS] as usize;
            min = parse_refs(&data, min, overflow)?;
            total += n as u64;
            if !overflow {
                return Ok(total);
            }
        }
        err(libc::EOVERFLOW)
    }
}
fn parse_refs(page: &[u8; 4096], min: u64, overflow: bool) -> Result<u64> {
    let count = page[NUM_ITEMS] as usize;
    if overflow && count != REFS_PER_PAGE {
        return Err(bad("incomplete rootref batch"));
    }
    let mut next = min;
    for n in 0..count {
        let id = u64at(page, 8 + 16 * n);
        if id < 256 || id < next {
            return Err(bad("unordered subvolume ids"));
        }
        next = id
            .checked_add(1)
            .ok_or_else(|| bad("invalid subvolume id"))?;
    }
    if count > 0 && next != u64at(page, 0) {
        return Err(bad("bad rootref cursor"));
    }
    Ok(next)
}

/// Request validation without automatic scrub repair on a single device.
/// The image is mounted rw by the worker, so normal metadata writes can occur.
impl Fd {
    pub fn scan_checksums(&self) -> Result<Value> {
        self.sync_fs()?;
        let mut info = [0; 1024];
        // SAFETY: btrfs_ioctl_fs_info_args, without extended fields.
        unsafe { self.ioctl(FS_INFO, &mut info) }?;
        let device = u64at(&info, 0);
        if u64at(&info, 8) != 1 || device == 0 {
            return Err(invalid("scrub requires one local device"));
        }
        let mut args = [0; 1024];
        put64(&mut args, 0, device);
        put64(&mut args, 16, u64::MAX);
        put64(&mut args, 24, 1); // BTRFS_SCRUB_READONLY
        // SAFETY: fixed 1 KiB btrfs_ioctl_scrub_args. Only report a completed
        // ioctl, never partial progress from a cancelled or unsuccessful run.
        unsafe { self.ioctl(0xc400_941b, &mut args) }?;
        scan_report(&args)
    }
}
fn scan_report(args: &[u8; 1024]) -> Result<Value> {
    let field = |idx: usize| u64at(args, 32 + 8 * idx);
    if u64at(args, 24) != 1 || field(3) == 0 {
        return Err(bad("incomplete scrub result"));
    }
    let clean = [4, 5, 6, 7, 8, 9, 10, 11, 12, 14]
        .iter()
        .all(|&index| field(index) == 0);
    Ok(json!({
        "repairRequested":false, "clean":clean,
        "dataBytes":field(2),"treeBytes":field(3),
        "readErrors":field(4),"checksumErrors":field(5),"verifyErrors":field(6),
        "noChecksum":field(7),"discardedChecksums":field(8),"superErrors":field(9),
        "allocationErrors":field(10),"uncorrectable":field(11),"corrected":field(12),
        "unverified":field(14)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn incomplete_or_error_counts_never_report_clean() {
        let mut a = [0; 1024];
        assert!(scan_report(&a).is_err());
        put64(&mut a, 24, 1);
        put64(&mut a, 56, 16384);
        assert_eq!(scan_report(&a).unwrap()["clean"], true);
        for n in [4, 5, 6, 7, 8, 9, 10, 11, 12, 14] {
            put64(&mut a, 32 + 8 * n, 1);
            assert_eq!(scan_report(&a).unwrap()["clean"], false);
            put64(&mut a, 32 + 8 * n, 0);
        }
    }
    #[test]
    fn validate_pagination_and_ordering() {
        let mut page = [0; 4096];
        assert_eq!(parse_refs(&page, 0, false).unwrap(), 0);
        assert!(parse_refs(&page, 0, true).is_err());
        page[NUM_ITEMS] = 255;
        for n in 0..255 {
            put64(&mut page, 8 + 16 * n, 300 + n as u64);
        }
        put64(&mut page, 0, 555);
        assert_eq!(parse_refs(&page, 0, true).unwrap(), 555);
        assert!(parse_refs(&page, 555, true).is_err());
        put64(&mut page, 0, 556);
        assert!(parse_refs(&page, 0, true).is_err());
        put64(&mut page, 0, 555);
        put64(&mut page, 24, 300);
        assert!(parse_refs(&page, 0, true).is_err());
    }
}
