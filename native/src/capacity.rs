// SPDX-License-Identifier: GPL-2.0-only
//! One fixed, unprivileged statfs query. No image, DM, mount or ioctl path.
use std::{io, mem::MaybeUninit};

pub fn read() -> io::Result<serde_json::Value> {
    let mut buf = MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: the buffer is large enough for the target libc and is only read
    // after successful initialization. The path is a constant C string.
    if unsafe { libc::statfs(c"/data".as_ptr(), buf.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let s = unsafe { buf.assume_init() };
    if s.f_type != 0xf2f52010 {
        return Err(io::Error::other("expected F2FS /data"));
    }
    canopy::split::device_preview(s.f_bsize, s.f_blocks, s.f_bfree, s.f_bavail)
        .ok_or_else(|| io::Error::other("unmatched F2FS capacity"))
}
