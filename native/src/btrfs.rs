// SPDX-License-Identifier: GPL-2.0-only
//! Linux UAPI offsets from linux/btrfs{,_tree}.h. Kept explicit to also support
//! the Android NDK and musl without fetching a C parser for every Cargo build.
//! All kernel-provided variable length fields are validated before indexing.
use crate::sys::*;
use std::io::Result;
pub const DATA: &str = "@userdata";
pub const HISTORY: &str = ".canopy";
pub const TOP: u64 = 5;
const FIRST: u64 = 256;
// SNAP_CREATE_V2 takes bit 1. GET_SUBVOL_INFO returns the root item flags (bit 0).
const RDONLY: u64 = 2;
const ROOT_RDONLY: u64 = 1;
const BY_ID: u64 = 16;

pub const SNAP_CREATE_V2: u32 = 0x50009417;
pub const SUBVOL_CREATE_V2: u32 = 0x50009418;
const GET_SUBVOL_INFO: u32 = 0x81f8943c;
const SNAP_DESTROY_V2: u32 = 0x5000943f;
const SNAP_DESTROY: u32 = 0x5000940f;
const TREE_SEARCH: u32 = 0xd0009411;
const FS_INFO: u32 = 0x8400941f;
const KEY_SIZE: usize = 104;
const HEADER: usize = 32;
const EXTENT_DATA: u32 = 108;
const INLINE: usize = 21;

#[derive(Debug, Clone)]
pub struct Info {
    pub id: u64,
    pub parent: u64,
    pub name: String,
    pub read_only: bool,
    pub uuid: [u8; 16],
    pub origin: [u8; 16],
    pub generation: u64,
    pub created: u64,
}
#[derive(Debug, Default)]
pub struct Usage {
    pub logical: u64,
    pub stored: u64,
    pub encoded: u64,
    pub extents: u64,
    pub methods: u32,
    #[cfg(feature = "guest")]
    pub encrypted_extents: u64,
}
impl Usage {
    pub fn add(&mut self, x: &Self) {
        self.logical += x.logical;
        self.stored += x.stored;
        self.encoded += x.encoded;
        self.extents += x.extents;
        self.methods |= x.methods;
    }
}
impl Fd {
    pub fn info(&self) -> Result<Info> {
        let st = self.stat()?;
        if !st.dir() || st.ino != FIRST {
            return Err(invalid("not a subvolume root"));
        }
        self.space()?;
        let mut b = [0u8; 504];
        // SAFETY: fixed-size btrfs_ioctl_get_subvol_info_args.
        unsafe { self.ioctl(GET_SUBVOL_INFO, &mut b) }?;
        let n = b[8..264]
            .iter()
            .position(|x| *x == 0)
            .ok_or_else(|| bad("subvolume name too long"))?;
        let name =
            String::from_utf8(b[8..8 + n].to_vec()).map_err(|_| bad("non-UTF-8 root name"))?;
        Ok(Info {
            id: u64at(&b, 0),
            parent: u64at(&b, 264),
            name,
            read_only: u64at(&b, 288) & ROOT_RDONLY != 0,
            uuid: b[296..312].try_into().unwrap(),
            origin: b[312..328].try_into().unwrap(),
            generation: u64at(&b, 280),
            created: u64at(&b, 392),
        })
    }
    pub fn fsid(&self) -> Result<[u8; 16]> {
        let mut b = [0u8; 1024];
        // SAFETY: FS_INFO, no requested extended fields.
        unsafe { self.ioctl(FS_INFO, &mut b) }?;
        Ok(b[16..32].try_into().unwrap())
    }
    #[cfg(all(feature = "guest", not(feature = "lkl")))]
    pub fn geometry(&self) -> Result<(u32, u32)> {
        let mut b = [0u8; 1024];
        // btrfs_ioctl_fs_info_args: nodesize / sectorsize.
        unsafe { self.ioctl(FS_INFO, &mut b) }?;
        Ok((u32at(&b, 32), u32at(&b, 36)))
    }
    pub fn make_subvolume(&self, name: &str, source: Option<&Fd>, read_only: bool) -> Result<Info> {
        let s = component(name)?;
        let mut b = [0u8; 4096];
        b[56..56 + s.as_bytes().len()].copy_from_slice(s.as_bytes());
        let origin = if let Some(src) = source {
            let origin = src.info()?.uuid;
            put64(&mut b, 0, src.number() as u64);
            if read_only {
                put64(&mut b, 16, RDONLY);
            }
            src.sync_fs()?;
            Some(origin)
        } else {
            None
        };
        // SAFETY: vol_args_v2 of exactly 4096 bytes, no qgroup inheritance pointer.
        unsafe {
            self.ioctl(
                if source.is_some() {
                    SNAP_CREATE_V2
                } else {
                    SUBVOL_CREATE_V2
                },
                &mut b,
            )
        }?;
        self.sync_fs()?;
        let info = self.dir(name)?.info()?;
        if info.name != name
            || info.read_only != read_only
            || origin.is_some_and(|p| p != info.origin)
        {
            return Err(bad("snapshot verification failed"));
        }
        Ok(info)
    }
    pub fn destroy_checked(&self, name: &str, expected: &Info, allow_legacy: bool) -> Result<()> {
        let s = component(name)?;
        let info = self.dir(name)?.info()?;
        if info.id < FIRST
            || info.uuid != expected.uuid
            || info.id != expected.id
            || info.name != name
            || info.read_only != expected.read_only
            || info.origin == [0; 16] && info.read_only
        {
            return err(libc::ESTALE);
        }
        let mut b = [0u8; 4096];
        put64(&mut b, 16, BY_ID);
        put64(&mut b, 56, info.id);
        // SAFETY: struct btrfs_ioctl_vol_args_v2 with the integer subvolume id.
        match unsafe { self.ioctl(SNAP_DESTROY_V2, &mut b) } {
            Err(e) if allow_legacy && e.raw_os_error() == Some(libc::ENOTTY) => {
                // 5.4 lab images are exclusively locked. Never use a name-based
                // fallback on the live Android userdata volume.
                b.fill(0);
                b[8..8 + s.as_bytes().len()].copy_from_slice(s.as_bytes());
                unsafe { self.ioctl(SNAP_DESTROY, &mut b) }?;
            }
            result => result?,
        }
        self.sync_fs()
    }
    /// Counts referenced data extents in sequentially imported files.
    /// Not a physical-space or exclusive-space measurement across snapshots.
    pub fn measure(&self) -> Result<Usage> {
        let st = self.stat()?;
        if !st.regular() {
            return err(libc::EINVAL);
        }
        let mut u = Usage {
            logical: st.size,
            ..Usage::default()
        };
        let mut b = [0u8; 4096];
        put64(&mut b, 8, st.ino);
        put64(&mut b, 16, st.ino);
        put64(&mut b, 32, u64::MAX);
        put64(&mut b, 48, u64::MAX);
        put32(&mut b, 56, EXTENT_DATA);
        put32(&mut b, 60, EXTENT_DATA);
        let mut next = 0u64;
        for _ in 0..4096 {
            put64(&mut b, 24, next);
            put32(&mut b, 64, 64);
            // SAFETY: btrfs_ioctl_search_args uses a fixed 4096-byte response.
            unsafe { self.ioctl(TREE_SEARCH, &mut b) }?;
            let count = u32at(&b, 64);
            if count == 0 {
                if u.logical != 0 && u.extents == 0 {
                    return Err(bad("extents not yet committed"));
                }
                return Ok(u);
            }
            next = parse_items(&b[KEY_SIZE..], count, st.ino, next, &mut u)?;
        }
        err(libc::EOVERFLOW)
    }
}
fn parse_items(mut b: &[u8], count: u32, ino: u64, mut next: u64, u: &mut Usage) -> Result<u64> {
    for _ in 0..count {
        if b.len() < HEADER
            || u64at(b, 8) != ino
            || u32at(b, 24) != EXTENT_DATA
            || u64at(b, 16) < next
        {
            return Err(bad("out-of-order Btrfs tree item"));
        }
        next = u64at(b, 16)
            .checked_add(1)
            .ok_or_else(|| bad("extent overflow"))?;
        let len = u32at(b, 28) as usize;
        b = &b[HEADER..];
        if len < INLINE || len > b.len() {
            return Err(bad("truncated Btrfs file extent"));
        }
        let item = &b[..len];
        let method = item[16];
        let (bytes, raw) = match item[20] {
            0 => ((len - INLINE) as u64, u64at(item, 8)),
            1 | 2 if len >= 53 => (u64at(item, 29), u64at(item, 45)),
            _ => return Err(bad("invalid Btrfs file extent")),
        };
        u.stored = u
            .stored
            .checked_add(bytes)
            .ok_or_else(|| bad("byte count overflow"))?;
        if method != 0 {
            u.encoded = u
                .encoded
                .checked_add(raw)
                .ok_or_else(|| bad("size overflow"))?;
        }
        u.methods |= 1u32.checked_shl(method as u32).unwrap_or(0);
        #[cfg(feature = "guest")]
        if item[17] == 1 {
            u.encrypted_extents += 1;
        }
        u.extents += 1;
        b = &b[len..];
    }
    Ok(next)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn extent_bounds() {
        let mut b = [0u8; 85];
        put64(&mut b, 8, 257);
        put32(&mut b, 24, 108);
        put32(&mut b, 28, 53);
        b[32 + 16] = 3;
        b[32 + 20] = 1;
        put64(&mut b, 32 + 29, 4096);
        put64(&mut b, 32 + 45, 131072);
        for n in 0..85 {
            assert!(parse_items(&b[..n], 1, 257, 0, &mut Usage::default()).is_err())
        }
        let mut s = Usage::default();
        assert_eq!(parse_items(&b, 1, 257, 0, &mut s).unwrap(), 1);
        assert_eq!((s.stored, s.encoded, s.methods), (4096, 131072, 8));
        assert!(parse_items(&b, 1, 257, 1, &mut s).is_err());
        assert!(parse_items(&b, 2, 257, 0, &mut s).is_err());
    }
}
