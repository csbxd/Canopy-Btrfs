// SPDX-License-Identifier: GPL-2.0-only
//! Optional Android input generator. No physical block target. Use one new,
//! sparse, F2FS-backed regular file for the preboot dirty-write experiment.
//! The actual /data remains mounted by Android throughout. Only a chroot in
//! a private namespace can see the lab as /data.
mod mounts;
mod ordinary;
mod sparse;
mod trial;
use crate::{
    lab::{check_private, loop_device, mount, private_namespace, umount},
    recovery_sample::ensure,
    sys::{Context, bad},
};
use mounts::empty_data;
use serde_json::{Value, json};
use std::{
    ffi::CString,
    fs::{self, File, OpenOptions},
    io::{Error, Read, Result, Write},
    os::unix::{
        fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt},
        io::AsRawFd,
    },
    path::Path,
};

const BASE: &str = "/data/local/tmp/canopy-ufs-lab";
const ENV: &str = "/data/local/tmp/canopy-ufs-lab/sandbox";
const TOP: &str = "/mnt/canopy";
const LOOP: &str = "/dev/canopy-loop";

fn call(n: i32) -> Result<()> {
    if n < 0 {
        Err(Error::last_os_error())
    } else {
        Ok(())
    }
}
fn bind(src: &str, to: &str) -> Result<()> {
    let target = format!("{ENV}{to}");
    File::create_new(&target)?;
    let (from, to) = (CString::new(src).unwrap(), CString::new(target).unwrap());
    // SAFETY: two fixed files inside a disposable, private mount namespace.
    call(unsafe {
        libc::mount(
            from.as_ptr(),
            to.as_ptr(),
            std::ptr::null(),
            libc::MS_BIND as _,
            std::ptr::null(),
        )
    })
}
fn isolate(path: &str) -> Result<()> {
    mount("tmpfs", ENV, "tmpfs", "mode=0700,size=16m")?;
    fs::DirBuilder::new()
        .mode(0o700)
        .create(format!("{ENV}/dev"))?;
    bind(path, LOOP)?;
    bind("/dev/urandom", "/dev/urandom")?;
    // SAFETY: new root created in this namespace. Retain only the anonymous
    // test file and the descriptors for recording the result outside.
    call(unsafe { libc::chroot(c"/data/local/tmp/canopy-ufs-lab/sandbox".as_ptr()) })?;
    std::env::set_current_dir("/")?;
    for path in ["/proc", "/mnt", TOP, "/data"] {
        fs::create_dir(path)?;
    }
    mount("proc", "/proc", "proc", "")?;
    ensure(
        empty_data(&fs::read_to_string("/proc/self/mountinfo")?),
        "private mount not empty",
    )
}

pub(super) fn run() -> Result<Value> {
    ensure(
        unsafe { libc::geteuid() } == 0 && std::process::id() != 1,
        "requires Android lab process",
    )?;
    ensure(
        fs::read_to_string("/proc/sys/kernel/osrelease")?.trim() == "5.10.276-android12-9-o-ds"
            && fs::read_to_string("/proc/self/mountinfo")?
                .lines()
                .any(|l| l.split_whitespace().nth(4) == Some("/data") && l.contains(" - f2fs ")),
        "unexpected ROM environment",
    )?;
    check_private(BASE)?;
    check_private(ENV)?;
    ensure(
        fs::canonicalize(BASE)? == Path::new(BASE)
            && fs::read_dir(ENV)?.next().is_none()
            && fs::read(format!("{BASE}/fixture"))? == b"Canopy synthetic UFS 1\n",
        "wrong test directory",
    )?;
    let dir = File::open(BASE)?;
    dir.try_lock().map_err(|_| bad("already running"))?;
    let mut stat = std::mem::MaybeUninit::<libc::statfs>::uninit();
    call(unsafe { libc::fstatfs(dir.as_raw_fd(), stat.as_mut_ptr()) })?;
    let stat = unsafe { stat.assume_init() };
    ensure(
        stat.f_type as u32 == 0xf2f52010
            && stat.f_bavail.saturating_mul(stat.f_bsize) > (4u64 << 30),
        "need free space on F2FS",
    )?;
    let input = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(format!("{BASE}/seed.sparse"))?;
    let meta = input.metadata()?;
    ensure(
        meta.is_file()
            && meta.uid() == 0
            && meta.nlink() == 1
            && meta.mode() & 0o077 == 0
            && meta.len() < 2 << 20,
        "invalid seed",
    )?;
    let mut bytes = Vec::new();
    input.take(2 << 20).read_to_end(&mut bytes)?;
    let new = |name: &str| {
        OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .mode(0o600)
            .open(format!("{BASE}/{name}"))
    };
    let disk = new("volume.img")?;
    ensure(
        disk.metadata()?.dev() == dir.metadata()?.dev(),
        "wrong backing file",
    )?;
    // No path to the large temporary file survives a process exit.
    fs::remove_file(format!("{BASE}/volume.img"))?;
    sparse::unpack(&bytes, &disk).ctx("expand sparse fixture")?;
    disk.sync_all()?;
    let mut output = new("capture.sparse")?;
    private_namespace().ctx("mount namespace")?;
    let (device, path) = loop_device(&disk).ctx("4 KiB loop")?;
    let st = device.metadata()?;
    ensure(
        st.file_type().is_block_device()
            && libc::major(st.rdev()) == 7
            && fs::metadata(&path).ctx("loop path")?.rdev() == st.rdev(),
        "expected a loop device",
    )?;
    // max_part may reserve several minors per loop. Resolve the actual
    // device number instead of assuming the suffix equals the minor.
    let sys = fs::canonicalize(format!("/sys/dev/block/7:{}", libc::minor(st.rdev())))
        .ctx("sysfs loop")?;
    ensure(
        sys.parent() == Some(Path::new("/sys/devices/virtual/block"))
            && sys.file_name() == Path::new(&path).file_name(),
        "loop path mismatch",
    )?;
    let queue = fs::read_to_string(sys.join("queue/logical_block_size")).ctx("logical size")?;
    let dio = fs::read_to_string(sys.join("loop/dio")).ctx("DIO status")?;
    ensure(
        queue.trim() == "4096" && dio.trim() == "1",
        "expected direct I/O with 4 KiB sectors",
    )?;
    isolate(&path).ctx("private Android test root")?;
    ensure(
        fs::metadata(LOOP).ctx("bound loop path")?.rdev() == st.rdev(),
        "device changed",
    )?;
    mount(LOOP, TOP, "btrfs", "subvolid=5,notreelog").ctx("mount disposable top")?;
    ensure(trial::ROUNDS.contains(&"cut-dirty"), "dirty round missing")?;
    let (record, copy) = trial::exercise("cut-dirty", &disk).ctx("interrupt UFS writer")?;
    let image = copy.ok_or_else(|| bad("missing pre-unmount image"))?;
    umount(TOP).ctx("unmount fixture")?;
    drop(device);
    output.write_all(&image)?;
    output.sync_all()?;
    dir.sync_all().ctx("publish capture")?;
    let physical = disk.metadata()?.blocks() * 512;
    Ok(
        json!({"schema":"canopy-ufs-1","disk_bytes":sparse::SIZE,"direct_io":true,"sector_bytes":4096,
        "backing":"F2FS regular file","allocated_bytes":physical,"captured_bytes":image.len(),
        "system_data_replaced":false,"result":record}),
    )
}
