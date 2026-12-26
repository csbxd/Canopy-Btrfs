// SPDX-License-Identifier: GPL-2.0-only
use crate::sys::*;
use std::{
    fs::{self, File, OpenOptions},
    io::{Error, ErrorKind, Result},
    os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt},
    path::Path,
};
const CONTENTS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/seed"));
pub const LEN: u64 = 512 << 20;
pub fn supported(len: u64) -> bool {
    [LEN, LEN * 2, LEN * 4, LEN * 8].contains(&len)
}
pub fn grow_backing(file: &File, cmd: &[&str]) -> Result<()> {
    let ["grow", mib] = cmd else { return Ok(()) };
    let bytes = match *mib {
        "1024" => LEN * 2,
        "2048" => LEN * 4,
        "4096" => LEN * 8,
        _ => return Err(invalid("unsupported target size")),
    };
    let old = file.metadata()?.len();
    if !supported(old) || bytes < old {
        return Err(invalid("shrinking is not supported"));
    }
    // Only our sparse, labeled template is eligible. Never shrink the backing
    // file on a partial failure: Btrfs might already have committed the grow.
    let mut superblock = [0u8; 4096];
    file.read_exact_at(&mut superblock, 65536)?;
    if &superblock[64..72] != b"_BHRfS_M" || &superblock[299..310] != b"CANOPY_LAB\0" {
        return Err(invalid("unexpected Btrfs template"));
    }
    if old < bytes {
        file.set_len(bytes)?;
        file.sync_all()?;
    }
    Ok(())
}

pub fn provision(path: &Path) -> Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| invalid("image directory required"))?;
    let st = fs::symlink_metadata(dir)?;
    if !st.is_dir() || st.uid() != unsafe { libc::geteuid() } || st.mode() & 0o022 != 0 {
        return err(libc::EPERM);
    }
    let parent = File::open(dir)?;
    parent
        .try_lock()
        .map_err(|_| Error::other("image directory in use"))?;
    match fs::symlink_metadata(path) {
        Ok(old)
            if old.is_file()
                && supported(old.len())
                && old.uid() == st.uid()
                && old.nlink() == 1
                && old.mode() & 0o077 == 0 =>
        {
            return Ok(());
        }
        Ok(_) => {
            return Err(invalid(
                "existing image has unexpected type, access or size",
            ));
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    if path.file_name().and_then(|p| p.to_str()) != Some("volume.img") {
        return Err(invalid("use volume.img"));
    }
    let tmp = dir.join(".canopy-creating");
    // Only a private, single-purpose directory is accepted. A previous power
    // interruption can leave an incomplete seed, never an existing volume.
    if let Ok(s) = fs::symlink_metadata(&tmp) {
        if !s.is_file() || s.uid() != st.uid() || s.nlink() != 1 || s.mode() & 0o077 != 0 {
            return err(libc::EPERM);
        }
        fs::remove_file(&tmp)?;
    }
    let file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?;
    file.set_len(LEN)?;
    if !CONTENTS.len().is_multiple_of(4100) || CONTENTS.is_empty() {
        return Err(bad("truncated seed"));
    }
    for s in CONTENTS.as_chunks::<4100>().0 {
        let offset = u32at(s, 0) as u64 * 4096;
        if offset >= LEN {
            return Err(bad("bad seed offset"));
        }
        file.write_all_at(&s[4..], offset)?;
    }
    file.sync_all()?;
    // Do not replace a concurrently created destination, even accidentally.
    use std::os::unix::io::AsRawFd;
    let d = parent.as_raw_fd();
    if unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            d,
            c".canopy-creating".as_ptr(),
            d,
            c"volume.img".as_ptr(),
            1,
        )
    } != 0
    {
        return Err(Error::last_os_error());
    }
    parent.sync_all()
}
