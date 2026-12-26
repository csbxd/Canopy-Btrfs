// SPDX-License-Identifier: GPL-2.0-only
//! Read-only follow-up on RMX3701. Not part of the app or its boot service.
//! Only two named, provisioned test volumes. No block device input.
#[cfg(all(
    target_os = "android",
    not(any(feature = "lkl", feature = "guest", feature = "embedded"))
))]
#[allow(dead_code)]
#[path = "../native/src/btrfs.rs"]
mod btrfs;
#[cfg(all(
    target_os = "android",
    not(any(feature = "lkl", feature = "guest", feature = "embedded"))
))]
#[allow(dead_code)]
#[path = "../native/src/health.rs"]
mod health;
#[cfg(all(
    target_os = "android",
    not(any(feature = "lkl", feature = "guest", feature = "embedded"))
))]
#[allow(dead_code)]
#[path = "../native/src/lab.rs"]
mod lab;
#[cfg(all(
    target_os = "android",
    not(any(feature = "lkl", feature = "guest", feature = "embedded"))
))]
#[allow(dead_code)]
#[path = "../native/src/sys.rs"]
mod sys;
#[cfg(all(
    target_os = "android",
    not(any(feature = "lkl", feature = "guest", feature = "embedded"))
))]
#[allow(dead_code)]
#[path = "../native/src/volume.rs"]
mod volume;
#[cfg(not(all(
    target_os = "android",
    not(any(feature = "lkl", feature = "guest", feature = "embedded"))
)))]
fn main() {
    eprintln!("use the standalone Android build without additional Cargo features");
    std::process::exit(2);
}
#[cfg(all(
    target_os = "android",
    not(any(feature = "lkl", feature = "guest", feature = "embedded"))
))]
fn main() -> std::io::Result<()> {
    use serde_json::{Value, json};
    use std::{
        ffi::CString,
        fs::{self, File},
        io::{Error, Read},
        os::unix::fs::{FileExt, FileTypeExt, MetadataExt, OpenOptionsExt},
        path::Path,
    };
    use sys::{Context, Fd, bad};
    use volume::{Volume, hex};
    const TMP: &str = "/data/local/tmp/canopy-readback";
    const NATIVE: &str = "/data/adb/canopy-native-lab";
    const APP: &str = "/data/user_de/0/io.github.csbxd.canopy.power/files/power";
    let args: Vec<_> = std::env::args().skip(1).collect();
    let base = match args.first().map(String::as_str) {
        Some("app") => APP,
        Some("native") => NATIVE,
        _ => return Err(bad("expected app or native")),
    };
    if args.len() != 1
        || unsafe { libc::geteuid() } != 0
        || fs::read_to_string("/proc/sys/kernel/osrelease")?.trim() != "5.10.276-android12-9-o-ds"
    {
        return Err(bad("wrong lab environment"));
    }
    lab::check_private(TMP)?;
    if fs::canonicalize(TMP)? != Path::new(TMP)
        || fs::read_dir(TMP)?.next().is_some()
        || fs::canonicalize(base)? != Path::new(base)
    {
        return Err(bad("wrong test path"));
    }
    let dir = File::open(base)?;
    let owner = dir.metadata()?;
    if !owner.is_dir()
        || owner.mode() & 0o077 != 0
        || (if base == APP {
            !(10000..20000).contains(&owner.uid())
        } else {
            owner.uid() != 0
        })
    {
        return Err(bad("not the test installation"));
    }
    dir.try_lock().map_err(|_| bad("operation in progress"))?;
    let regular = |name: &str| -> std::io::Result<File> {
        let f = File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(format!("{base}/{name}"))?;
        let meta = f.metadata()?;
        if !meta.is_file()
            || meta.nlink() != 1
            || meta.uid() != owner.uid()
            || meta.mode() & 0o077 != 0
            || meta.dev() != owner.dev()
        {
            return Err(bad("wrong regular file"));
        }
        Ok(f)
    };
    let mut raw = Vec::new();
    regular("journal.json")?.take(65537).read_to_end(&mut raw)?;
    if raw.len() > 65536 {
        return Err(bad("oversized receipt"));
    }
    let j: Value = serde_json::from_slice(&raw)?;
    let f = regular("volume.raw")?;
    f.try_lock().map_err(|_| bad("busy test image"))?;
    let mut sb = [0; 4096];
    f.read_exact_at(&mut sb, 65536)?;
    if j["status"] != if base == APP { "recovered" } else { "complete" }
        || f.metadata()?.len() != 1_004_885_045_248
        || j["inode"] != f.metadata()?.ino()
        || &sb[64..72] != b"_BHRfS_M"
        || &sb[299..310] != b"CANOPY_LAB\0"
        || hex(&sb[32..48]) != j["fsid"]
        || sys::u64at(&sb, 136) != 1
    {
        return Err(bad("volume identity mismatch"));
    }
    lab::private_namespace()?;
    let (device, path) = lab::loop_device(&f).ctx("read-only loop")?;
    let node = device.metadata()?;
    if !node.file_type().is_block_device()
        || libc::major(node.rdev()) != 7
        || node.rdev() != fs::metadata(&path)?.rdev()
    {
        return Err(bad("not a loop device"));
    }
    let sys = format!("/sys/dev/block/7:{}", libc::minor(node.rdev()));
    if fs::read_to_string(format!("{sys}/ro"))?.trim() != "1"
        || fs::read_to_string(format!("{sys}/queue/logical_block_size"))?.trim() != "4096"
    {
        return Err(bad("loop not read-only or wrong geometry"));
    }
    let name = CString::new(path).unwrap();
    let target = CString::new(TMP).unwrap();
    let flags =
        libc::MS_RDONLY | libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOEXEC | libc::MS_NOATIME;
    // SAFETY: the loop already has a read-only backing fd. Never replay a
    // tree log during the independent check. No repair operation requested.
    if unsafe {
        libc::mount(
            name.as_ptr(),
            target.as_ptr(),
            c"btrfs".as_ptr(),
            flags as _,
            c"subvolid=5,nologreplay,notreelog".as_ptr().cast(),
        )
    } != 0
    {
        return Err(Error::last_os_error());
    }
    let audit = (|| -> std::io::Result<Value> {
        let v = Volume::open(Fd::root(TMP)?, None, true)?;
        if j["fsid"] != hex(&v.top.fsid()?) || j["original"] != hex(&v.data.info()?.uuid) {
            return Err(bad("wrong root"));
        }
        let scrub = v.top.scan_checksums().ctx("read-only Btrfs scrub")?;
        let health = v.data.health()?;
        if scrub["clean"] != true || scrub["repairRequested"] != false || scrub["dataBytes"] == 0 {
            return Err(bad("scrub did not finish cleanly"));
        }
        Ok(
            json!({"scope":args[0],"loop_read_only":true,"mount_read_only":true,"tree_log_replay":false,
           "same_original":true,"active":v.data.info()?.id,"health":health,"scrub":scrub}),
        )
    })();
    lab::umount(TMP)?;
    drop(device);
    println!("{}", audit?);
    Ok(())
}
