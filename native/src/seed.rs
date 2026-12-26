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
                && old.len() == LEN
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
    if CONTENTS.len() % 4100 != 0 || CONTENTS.is_empty() {
        return Err(bad("truncated seed"));
    }
    for s in CONTENTS.chunks_exact(4100) {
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
