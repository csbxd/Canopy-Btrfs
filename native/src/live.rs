// SPDX-License-Identifier: GPL-2.0-only
//! Access only an already provisioned, mounted Btrfs @userdata. No mount,
//! mkfs, fstab edit, data import, restore or top-level initialization here.
use crate::{sys::*, volume::Volume};
use serde_json::Value;
use std::{
    fs::File,
    io::{Error, Result},
    os::unix::fs::MetadataExt,
};

pub fn manage(args: &[&str]) -> Result<Option<Value>> {
    if !matches!(
        args,
        ["status"]
            | ["snapshot", _]
            | ["drop", _, _]
            | ["policy", _]
            | ["keep", _, _, "on" | "off"]
    ) {
        return Err(invalid("unsupported command on live userdata"));
    }
    if unsafe { libc::geteuid() } != 0 {
        return err(libc::EPERM);
    }
    let data = Fd::root("/data")?;
    data.space().ctx("/data must already be Btrfs")?;
    let st = std::fs::symlink_metadata("/mnt/canopy")?;
    if !st.is_dir() || st.uid() != 0 || st.mode() & 0o022 != 0 {
        return err(libc::EPERM);
    }
    let lock = File::open("/mnt/canopy")?;
    if lock.metadata()?.ino() != 256 {
        return err(libc::EXDEV);
    }
    lock.try_lock()
        .map_err(|_| Error::other("another manager is active"))?;
    let top = Fd::root("/mnt/canopy")?;
    let v = Volume::open(top, Some(data), true).ctx("validate @userdata and .canopy")?;
    crate::op(v, args, &mut std::io::empty())
}
