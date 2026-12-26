// SPDX-License-Identifier: GPL-2.0-only
//! The image file belongs to the app. A host advisory lock lasts through final
//! unmount and fdatasync. LKL only sees a single virtio block device.
use crate::sys::*;
use std::{
    ffi::CStr,
    fs::OpenOptions,
    io::{Error, Result},
    os::unix::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawFd,
    },
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

unsafe extern "C" {
    fn canopy_mount(fd: i32, path: *mut u8, len: usize) -> i32;
    #[cfg(feature = "local-recovery")]
    fn canopy_mount_recovery(fd: i32, path: *mut u8, len: usize) -> i32;
    fn canopy_unmount() -> i32;
}
static STARTED: AtomicBool = AtomicBool::new(false);
pub fn mounted<T>(path: &Path, _cmd: &[&str], action: impl FnOnce(Fd) -> Result<T>) -> Result<T> {
    if STARTED.swap(true, Ordering::SeqCst) {
        return err(libc::EALREADY);
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file()
        || meta.nlink() != 1
        || meta.uid() != unsafe { libc::geteuid() }
        || !(128 << 20..=4096u64 << 20).contains(&meta.len())
        || meta.len() % 4096 != 0
    {
        return Err(invalid("requires a private regular disk image"));
    }
    file.try_lock()
        .map_err(|_| Error::other("another operation holds the image"))?;
    #[cfg(feature = "embedded")]
    crate::seed::grow_backing(&file, _cmd)?;
    run_mount(&file, canopy_mount, action)
}

#[cfg(feature = "local-recovery")]
pub(crate) fn isolated<T>(file: &std::fs::File, action: impl FnOnce(Fd) -> Result<T>) -> Result<T> {
    if STARTED.swap(true, Ordering::SeqCst) {
        return err(libc::EALREADY);
    }
    run_mount(file, canopy_mount_recovery, action)
}
fn run_mount<T>(
    file: &std::fs::File,
    mount: unsafe extern "C" fn(i32, *mut u8, usize) -> i32,
    action: impl FnOnce(Fd) -> Result<T>,
) -> Result<T> {
    let mut buf = [0u8; 64];
    // SAFETY: file stays open for this process's one LKL lifetime.
    let rc = unsafe { mount(file.as_raw_fd(), buf.as_mut_ptr(), buf.len()) };
    if rc < 0 {
        return err(-rc).ctx("Btrfs mount");
    }
    let result = (|| {
        let mount = CStr::from_bytes_until_nul(&buf)
            .map_err(|_| bad("mount path"))?
            .to_str()
            .map_err(|_| bad("mount path"))?;
        let top = Fd::root(mount).ctx("open Btrfs root")?;
        action(top)
    })();
    // All Btrfs Fds must have been dropped by action. The binary only returns
    // serialized data across this boundary, never an LKL file descriptor.
    let rc = unsafe { canopy_unmount() };
    if rc < 0 {
        return err(-rc).ctx("Btrfs unmount");
    }
    file.sync_data()?;
    result
}
