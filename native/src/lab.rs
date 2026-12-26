// SPDX-License-Identifier: GPL-2.0-only
//! Synthetic Android layout. The host-side entry point has a fixed parent
//! directory and never mounts over /data. Only PID 1 in the QEMU initramfs can
//! select /data as a mount target. There is no format or physical-disk API.
use crate::{sys::*, volume::*};
use serde_json::{Value, json};
use std::{
    ffi::CString,
    fs::{self, File, OpenOptions},
    io::{Error, Read, Result},
    os::unix::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawFd,
    },
    path::Path,
};

const LOOP_SET_FD: libc::c_ulong = 0x4c00;
const LOOP_CLR_FD: libc::c_ulong = 0x4c01;
const LOOP_SET_STATUS64: libc::c_ulong = 0x4c04;
const LOOP_CTL_GET_FREE: libc::c_ulong = 0x4c82;
const LAB: &str = "/data/local/tmp/canopy-kernel-test";

/// Read back the public policy modes and extent flags of a single synthetic
/// file in our Android SDK guest. Never part of either APK executable.
#[cfg(feature = "guest")]
pub fn android_sample() -> Result<Value> {
    if !crate::virtual_kernel::supported(&fs::read_to_string("/proc/sys/kernel/osrelease")?)
        || !fs::read_to_string("/proc/bootconfig")?.contains("CANOPYEMU")
    {
        return err(libc::EPERM);
    }
    let data = Fd::root("/data")?;
    let active = data.info()?;
    if !matches!(active.name.as_str(), crate::btrfs::DATA | "@canopy-trial") || active.read_only {
        return err(libc::EXDEV);
    }
    let sample = data.dir("local")?.dir("tmp")?.reader("canopy-corpus")?;
    let mut policy = [0u8; 32];
    put64(&mut policy, 0, 24);
    // SAFETY: room for the public fscrypt v2 policy and its size.
    unsafe { sample.ioctl(0xc0096616, &mut policy) }?;
    if u64at(&policy, 0) != 24 || policy[8..11] != [2, 1, 4] {
        return Err(bad("expected a v2 encrypted test file"));
    }
    let flags = policy[11];
    // Do not include the key identifier in diagnostics.
    policy.fill(0);
    let u = sample.measure()?;
    if u.logical != 4 << 20 || u.extents == 0 || u.encrypted_extents != u.extents {
        return Err(bad("incomplete encrypted extent coverage"));
    }
    Ok(
        json!({"policy_version":2,"contents":"AES-256-XTS","names":"AES-256-CTS",
        "flags":flags,"logical":u.logical,"referenced":u.stored,"encoded":u.encoded,
        "extents":u.extents,"encrypted_extents":u.encrypted_extents,"methods":u.methods}),
    )
}

fn code(n: i32) -> Result<i32> {
    if n < 0 {
        Err(Error::last_os_error())
    } else {
        Ok(n)
    }
}
pub(crate) fn private_namespace() -> Result<()> {
    // Do not propagate the ephemeral mounts into Android's init namespace.
    unsafe {
        code(libc::unshare(libc::CLONE_NEWNS))?;
        code(libc::mount(
            std::ptr::null(),
            c"/".as_ptr(),
            std::ptr::null(),
            (libc::MS_PRIVATE | libc::MS_REC) as _,
            std::ptr::null(),
        ))?;
    }
    Ok(())
}
pub(crate) fn mount(src: &str, to: &str, kind: &str, options: &str) -> Result<()> {
    let dev = CString::new(src).unwrap();
    let dst = CString::new(to).unwrap();
    let ty = CString::new(kind).unwrap();
    let opt = CString::new(options).unwrap();
    let mut flags = libc::MS_NOSUID | libc::MS_NOATIME;
    if kind == "btrfs" {
        flags |= libc::MS_NODEV | libc::MS_NOEXEC
    }
    unsafe {
        code(libc::mount(
            dev.as_ptr(),
            dst.as_ptr(),
            ty.as_ptr(),
            flags as _,
            opt.as_ptr().cast(),
        ))?;
    }
    Ok(())
}
pub(crate) fn umount(path: &str) -> Result<()> {
    let to = CString::new(path).unwrap();
    unsafe {
        code(libc::umount2(to.as_ptr(), 0))?;
    }
    Ok(())
}
pub(crate) fn check_private(path: &str) -> Result<()> {
    let st = fs::symlink_metadata(path)?;
    if !st.is_dir() || st.uid() != 0 || st.mode() & 0o077 != 0 {
        return err(libc::EPERM);
    }
    Ok(())
}
// The setup descriptor must be writable. Hold a *read-only* reference
// afterwards, so a filesystem can claim the device on kernels built with
// CONFIG_BLK_DEV_WRITE_MOUNTED=n. AUTOCLEAR lasts until that last reference.
pub(crate) fn loop_device(img: &File) -> Result<(File, String)> {
    let control = OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/loop-control")?;
    for _ in 0..16 {
        let id = code(unsafe { libc::ioctl(control.as_raw_fd(), LOOP_CTL_GET_FREE as _, 0) })?;
        let path = if Path::new("/dev/block").exists() {
            format!("/dev/block/loop{id}")
        } else {
            format!("/dev/loop{id}")
        };
        // Android's ueventd may need a moment to create a new loop node.
        for _ in 0..50 {
            if Path::new(&path).exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let device = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&path)?;
        let fd = device.as_raw_fd();
        // Android's libdm configures 4 KiB sectors and direct I/O. LOOP_CONFIGURE
        // sets both before any reads, including the kernel's partition scan.
        #[cfg(target_os = "android")]
        {
            let mut cfg = [0u64; 38]; // linux/loop.h: struct loop_config
            cfg[0] = img.as_raw_fd() as u64 | (4096u64 << 32);
            cfg[7] = (4u64 | 16) << 32; // LO_FLAGS_AUTOCLEAR | LO_FLAGS_DIRECT_IO
            match code(unsafe { libc::ioctl(fd, 0x4c0a as _, cfg.as_ptr()) }) {
                Ok(_) => return Ok((File::open(&path)?, path)),
                Err(e) if e.raw_os_error() == Some(libc::EBUSY) => continue,
                Err(e) if e.raw_os_error() == Some(libc::ENOTTY) => {}
                Err(e) => return Err(e),
            }
        }
        if let Err(e) = code(unsafe { libc::ioctl(fd, LOOP_SET_FD as _, img.as_raw_fd()) }) {
            if e.raw_os_error() == Some(libc::EBUSY) {
                continue;
            }
            return Err(e);
        }
        let mut info = [0u64; 29]; // sizeof(loop_info64) == 232, lo_flags at 52
        info[6] = 4u64 << 32; // LO_FLAGS_AUTOCLEAR
        if let Err(e) = code(unsafe { libc::ioctl(fd, LOOP_SET_STATUS64 as _, info.as_ptr()) }) {
            unsafe {
                libc::ioctl(fd, LOOP_CLR_FD as _, 0);
            }
            return Err(e);
        }
        return Ok((File::open(&path)?, path));
    }
    err(libc::EBUSY)
}
pub(crate) fn capabilities(dir: &Fd) -> Result<Value> {
    dir.mkdir("capabilities")?;
    let d = dir.dir("capabilities")?;
    let mut policy = [0u8; 32];
    put64(&mut policy, 0, 24);
    // Read only the status, never a key or secret. Empty, fresh test directory.
    let get_policy = unsafe { d.ioctl(0xc0096616, &mut policy) };
    let mut project = [0u8; 28];
    let get_project = unsafe { d.ioctl(0x801c581f, &mut project) };
    let mut project_applied = false;
    let mut set_project = None;
    if get_project.is_ok() {
        put32(&mut project, 0, 0x200);
        put32(&mut project, 12, 14201);
        let result = unsafe { d.ioctl(0x401c5820, &mut project) };
        set_project = result.as_ref().err().and_then(Error::raw_os_error);
        project.fill(0);
        if result.is_ok() && unsafe { d.ioctl(0x801c581f, &mut project) }.is_ok() {
            project_applied = u32at(&project, 12) == 14201 && u32at(&project, 0) & 0x200 != 0;
        }
    }
    let mut flags = [0u8; 8];
    put32(&mut flags, 0, 0x40000000);
    let set_casefold = unsafe { d.ioctl(0x40086602, &mut flags) };
    flags.fill(0);
    let casefold = set_casefold.is_ok()
        && unsafe { d.ioctl(0x80086601, &mut flags) }.is_ok()
        && u32at(&flags, 0) & 0x40000000 != 0;
    // FS_IOC_ENABLE_VERITY on our own file. No hidden data and no verification keys.
    let mut file = dir.create("verity-probe")?;
    std::io::Write::write_all(&mut file, b"Canopy fs-verity probe\n")?;
    file.sync_file()?;
    drop(file);
    let f = dir.reader("verity-probe")?;
    let mut arg = [0u8; 128];
    put32(&mut arg, 0, 1);
    put32(&mut arg, 4, 1);
    put32(&mut arg, 8, 4096);
    let verity = unsafe { f.ioctl(0x40806685, &mut arg) };
    Ok(
        json!({"fscrypt_policy_errno":get_policy.err().and_then(|e|e.raw_os_error()),
        "project_quota_id_roundtrip":project_applied,
        "fsgetxattr_errno":get_project.err().and_then(|e|e.raw_os_error()),"fssetxattr_errno":set_project,
        "casefold_bit_roundtrip":casefold,"casefold_errno":set_casefold.err().and_then(|e|e.raw_os_error()),
        "fsverity_enabled":verity.is_ok(),"fsverity_errno":verity.err().and_then(|e|e.raw_os_error())}),
    )
}
fn verify_bytes(mut fd: Fd, expected: &[u8]) -> Result<()> {
    let mut got = Vec::new();
    fd.read_to_end(&mut got)?;
    if expected != got {
        return Err(bad("read-back mismatch"));
    }
    Ok(())
}
fn exercise(v: &Volume) -> Result<Value> {
    let capabilities = capabilities(&v.data).ctx("capabilities")?;
    let mut stats = Vec::new();
    let dense = (0..(4 << 20)).map(|i| (i % 251) as u8).collect::<Vec<_>>();
    v.policy("zstd")?;
    v.import("dense", dense.as_slice(), false)?;
    let d = v.file(ACTIVE, "dense")?;
    let dense_result = d.measure()?;
    verify_bytes(d, &dense)?;
    println!("CANOPY_CONTROL dense={dense_result:?}");
    let payload = b"Android data on Btrfs. Example. ".repeat(131072);
    assert_eq!(payload.len(), 4 << 20);
    for (method, bit) in [("none", 1), ("zstd", 8), ("lzo", 4), ("zlib", 2)] {
        v.policy(method).ctx("property")?;
        v.import(method, payload.as_slice(), false).ctx("write")?;
        let f = v.file(ACTIVE, method)?;
        let u = f.measure().ctx("tree search")?;
        println!("CANOPY_MEASURE {method} {u:?}");
        verify_bytes(f, &payload)?;
        if u.logical != payload.len() as u64
            || u.methods & bit == 0
            || (method != "none" && (u.encoded == 0 || u.stored >= u.logical))
        {
            return Err(bad("compression did not match request"));
        }
        stats.push(json!({"method":method,"logical":u.logical,"stored":u.stored,"encoded":u.encoded,"extents":u.extents}));
    }
    v.policy("zstd")?;
    // A deliberately nested subvolume demonstrates Btrfs' snapshot boundary.
    v.data.make_subvolume("nested", None, false).ctx("nested")?;
    let nested = v.data.dir("nested")?;
    nested.create("only-in-child")?;
    let state = v.data.health().ctx("read Btrfs statistics")?;
    if state["nestedSubvolumes"] != 1
        || state["devices"] != 1
        || state["deviceErrors"]["corruption"] != 0
    {
        return Err(bad(
            "unexpected snapshot boundary or missing single-device counters",
        ));
    }
    let (key, snap) = v.save("before").ctx("snapshot")?;
    let (s, info) = v.snapshot(&key)?;
    let ro_error = s.create("deny-write").err().and_then(|e| e.raw_os_error());
    if ro_error != Some(libc::EROFS) {
        return Err(bad("write to read-only snapshot not rejected"));
    }
    let stub = s.dir("nested")?;
    if !stub.names(32)?.is_empty() {
        return Err(bad("unexpected nested data"));
    }
    v.import("zstd", &b"changed"[..], true)?;
    verify_bytes(v.file(&key, "zstd")?, &payload)?;
    verify_bytes(v.file(ACTIVE, "zstd")?, b"changed")?;
    let test_clone = v.history.make_subvolume("clone", Some(&s), false)?;
    let clone = v.history.dir("clone")?;
    verify_bytes(clone.reader("f-7a737464")?, &payload)?;
    clone.create("writable")?;
    drop(clone);
    v.history.destroy_checked("clone", &test_clone, true)?;
    drop(stub);
    drop(s);
    let changed = v.data.info()?;
    if !snap.read_only || snap.uuid != info.uuid || info.origin != changed.uuid {
        return Err(bad("identity check"));
    }
    Ok(
        json!({"dense_stored":dense_result.stored,"capacity":v.data.space()?.total,"source":changed.id,"snapshot":snap.id,
        "readonly_errno":ro_error,"old_content_preserved":true,"writable_clone":true,
        "nested_excluded":true,"health":state,"capabilities":capabilities,"compression":stats,"key":key,"uuid":hex(&snap.uuid)}),
    )
}
struct ScratchDir<'a>(&'a str);
impl<'a> ScratchDir<'a> {
    fn new(path: &'a str) -> Result<Self> {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(path)?;
        Ok(Self(path))
    }
}
impl Drop for ScratchDir<'_> {
    fn drop(&mut self) {
        // Mounts exist exclusively in this process's private namespace.
        if fs::remove_dir(self.0).is_err() {
            let _ = umount(self.0);
            let _ = fs::remove_dir(self.0);
        }
    }
}
/// QEMU-only, synthetic Linux data tree. Switch to a writable candidate while
/// /data is completely unmounted, inspect it, then put the original back.
/// Both roots remain reachable after the exchange. Android live mode never
/// calls this code and the APK does not include the guest feature.
#[cfg(feature = "guest")]
fn offline_selection(v: &Volume, node: &str, key: &str) -> Result<()> {
    if std::process::id() != 1 || !Path::new("/canopy-guest").is_file() {
        return err(libc::EPERM);
    }
    let before = v.data.info()?;
    let (old, _) = v.snapshot(key)?;
    let candidate = v.top.make_subvolume("@candidate", Some(&old), false)?;
    drop(old);
    v.top.rename(crate::btrfs::DATA, "@candidate", 2)?;
    v.top.sync_fs()?;
    mount(node, "/data", "btrfs", "subvol=@userdata")?;
    {
        let selected = Fd::root("/data")?;
        if selected.info()?.uuid != candidate.uuid {
            return Err(bad("wrong candidate"));
        }
        let previous = b"Android data on Btrfs. Example. ".repeat(131072);
        verify_bytes(selected.reader("f-7a737464")?, &previous)?;
        selected.create("candidate-only")?;
        selected.sync_fs()?;
    }
    umount("/data")?;
    v.top.rename(crate::btrfs::DATA, "@candidate", 2)?;
    v.top.sync_fs()?;
    mount(node, "/data", "btrfs", "subvol=@userdata")?;
    {
        let selected = Fd::root("/data")?;
        if selected.info()?.uuid != before.uuid {
            return Err(bad("wrong rollback root"));
        }
        verify_bytes(selected.reader("f-7a737464")?, b"changed")?;
        if !selected
            .dir("nested")?
            .names(16)?
            .iter()
            .any(|s| s == "only-in-child")
            || selected.names(64)?.iter().any(|s| s == "candidate-only")
        {
            return Err(bad("rollback contents"));
        }
    }
    umount("/data")?;
    v.top.destroy_checked("@candidate", &candidate, true)?;
    Ok(())
}

fn trial(base: &str, data: &str) -> Result<Value> {
    let parent = if data == "/data" {
        fs::create_dir_all("/mnt")?;
        "/mnt/canopy".to_string()
    } else {
        format!("{base}/top")
    };
    let _parent_guard = ScratchDir::new(&parent).ctx("new top-level mount point")?;
    let _data_guard = ScratchDir::new(data).ctx("new data mount point")?;
    let image = format!("{base}/volume.img");
    let disk = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(image)?;
    let st = disk.metadata()?;
    if !st.is_file()
        || st.uid() != 0
        || st.nlink() != 1
        || st.mode() & 0o077 != 0
        || st.len() != 256 << 20
    {
        return Err(invalid("test requires a private, new 256 MiB image"));
    }
    disk.try_lock().map_err(|_| Error::other("locked image"))?;
    let (dev, path) = loop_device(&disk).ctx("loop")?;
    mount(&path, &parent, "btrfs", "subvolid=5").ctx("top-level mount")?;
    let top = Fd::root(&parent)?;
    if !top.names(8)?.is_empty() {
        return Err(invalid("requires a fresh, empty test volume"));
    }
    layout(&top).ctx("subvolume layout")?;
    mount(&path, data, "btrfs", "subvol=@userdata").ctx("data mount")?;
    let active = Fd::root(data)?;
    let vol = Volume::open(top, Some(active), false).ctx("verify mount")?;
    let mut result = exercise(&vol).ctx("exercise")?;
    #[cfg(feature = "guest")]
    if data == "/data" {
        use crate::live::manage;
        let initial = manage(&["status"]).ctx("live status")?.unwrap();
        if initial["engine"] != "userdata" || !initial["files"].as_array().unwrap().is_empty() {
            return Err(bad("live status scope"));
        }
        manage(&["policy", "zlib"])?;
        let j = manage(&["snapshot", "guest-check"])?.unwrap();
        if j["policy"] != "zlib"
            || j["snapshots"][0]["label"] != "guest-check"
            || manage(&["restore", "anything", "anything"]).is_ok()
            || manage(&["remove", "foo"]).is_ok()
            || manage(&["scrub"]).is_ok()
            || manage(&["compare", "foo", "bar"]).is_ok()
        {
            return Err(bad("live command gate"));
        }
        result["live_command_gate"] = json!(true);
        let (node, sector) = vol.data.geometry()?;
        result["btrfs_node_size"] = json!(node);
        result["btrfs_sector_size"] = json!(sector);
        let name = j["snapshots"][0]["name"].as_str().unwrap();
        let uuid = j["snapshots"][0]["uuid"].as_str().unwrap();
        match manage(&["drop", name, uuid]) {
            Ok(_) => result["live_delete_by_id"] = json!(true),
            Err(e) if e.to_string().contains("os error 25") => {
                result["live_delete_by_id"] = json!(false);
                vol.delete_snapshot(name, uuid)?;
            }
            Err(e) => return Err(e),
        }
    }
    drop(vol);
    umount(data).ctx("unmount data")?;
    umount(&parent).ctx("unmount top")?;
    disk.sync_data()?;
    // Reopen after unmount. No open Btrfs fd is carried through this boundary.
    mount(&path, &parent, "btrfs", "subvolid=5").ctx("remount")?;
    let v = Volume::open(Fd::root(&parent)?, None, false)?;
    let key = result["key"].as_str().unwrap();
    let uuid = result["uuid"].as_str().unwrap();
    let restored = v.file(key, "zstd")?.measure()?;
    if restored.logical != 4 << 20 || restored.encoded == 0 {
        return Err(bad("lost snapshot after remount"));
    }
    verify_bytes(v.file(ACTIVE, "zstd")?, b"changed")?;
    #[cfg(feature = "guest")]
    if data == "/data" {
        offline_selection(&v, &path, key).ctx("offline root trial")?;
    }
    v.delete_snapshot(key, uuid).ctx("delete")?;
    if v.snapshot(key).is_ok() {
        return Err(bad("snapshot still present"));
    }
    drop(v);
    umount(&parent)?;
    drop(dev);
    disk.sync_all()?;

    result.as_object_mut().unwrap().remove("key");
    result.as_object_mut().unwrap().remove("uuid");
    #[cfg(feature = "guest")]
    if data == "/data" {
        result["offline_switch_and_rollback"] = json!(true);
    }
    result["remount_and_delete"] = json!(true);
    result["mount"] = json!(data);
    result["kernel"] = json!(fs::read_to_string("/proc/sys/kernel/osrelease")?.trim());
    result["page_size"] = json!(unsafe { libc::sysconf(libc::_SC_PAGESIZE) });
    Ok(result)
}
pub fn device() -> Result<Value> {
    check_private(LAB)?;
    private_namespace().ctx("isolate mounts")?;
    trial(LAB, &format!("{LAB}/data-test"))
}

#[cfg(feature = "guest")]
pub fn init() -> ! {
    assert_eq!(std::process::id(), 1);
    let r = (|| {
        mount("devtmpfs", "/dev", "devtmpfs", "")?;
        mount("proc", "/proc", "proc", "")?;
        mount("sysfs", "/sys", "sysfs", "")?;
        if !Path::new("/canopy-guest").is_file() {
            return err(libc::EPERM);
        }
        #[cfg(not(feature = "embedded"))]
        if Path::new("/lab/continuity").is_file() {
            return crate::continuity::run();
        }
        if Path::new("/lab/experimental-v7").exists() {
            return crate::layer::native_experiment();
        }
        if Path::new("/lab/f2fs.raw").exists() {
            return crate::layer::experiment().map(|mut r| {
                r["kernel"] = json!(
                    fs::read_to_string("/proc/sys/kernel/osrelease")
                        .unwrap_or_default()
                        .trim()
                );
                r
            });
        }
        trial("/lab", "/data")
    })();
    match r {
        Ok(v) => println!("CANOPY_PASS {v}"),
        Err(e) => println!("CANOPY_FAIL {e:?}"),
    }
    use std::io::Write;
    std::io::stdout().flush().ok();
    // Flush the emulated PL011 transmit queue as well as userspace. A
    // poweroff can otherwise cut the last JSON object at the FIFO boundary.
    unsafe {
        libc::tcdrain(libc::STDOUT_FILENO);
        libc::sync();
        libc::reboot(libc::RB_POWER_OFF);
    }
    loop {
        std::thread::park()
    }
}

#[cfg(feature = "embedded")]
pub fn persistent(cmd: &[&str], body: &mut dyn Read) -> Result<Option<Value>> {
    const BASE: &str = "/data/adb/canopy-btrfs";
    const IMAGE: &str = "/data/adb/canopy-btrfs/volume.img";
    const MNT: &str = "/data/adb/canopy-btrfs/mnt";
    use std::os::unix::fs::DirBuilderExt;
    if unsafe { libc::geteuid() } != 0 {
        return err(libc::EPERM);
    }
    if !fs::read_to_string("/proc/filesystems")?
        .lines()
        .any(|s| s.split_whitespace().last() == Some("btrfs"))
    {
        return Err(invalid("kernel Btrfs driver not active"));
    }
    check_private("/data/adb")?;
    if cmd == ["init"] {
        try_existing(fs::DirBuilder::new().mode(0o700).create(BASE))?
    }
    check_private(BASE)?;
    private_namespace()?;
    if cmd == ["init"] {
        crate::seed::provision(Path::new(IMAGE))?;
    }
    let disk = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(IMAGE)?;
    let st = disk.metadata()?;
    if !st.is_file()
        || st.uid() != 0
        || st.mode() & 0o077 != 0
        || st.nlink() != 1
        || !crate::seed::supported(st.len())
    {
        return Err(invalid("not the private kernel volume"));
    }
    disk.try_lock().map_err(|_| Error::other("volume busy"))?;
    crate::seed::grow_backing(&disk, cmd)?;
    try_existing(fs::DirBuilder::new().mode(0o700).create(MNT))?;
    check_private(MNT)?;
    if fs::read_dir(MNT)?.next().is_some() {
        return err(libc::EBUSY);
    }
    let (dev, path) = loop_device(&disk).ctx("allocate loop")?;
    mount(&path, MNT, "btrfs", "subvolid=5").ctx("mount private kernel image")?;
    let result = (|| {
        let top = Fd::root(MNT)?;
        if cmd == ["init"] {
            layout(&top)?
        }
        let v = Volume::open(top, None, false)?;
        v.cleanup_private()?;
        crate::op(v, cmd, body)
    })();
    umount(MNT).ctx("unmount private kernel image")?;
    drop(dev);
    disk.sync_all()?;
    result
}
