// SPDX-License-Identifier: GPL-2.0-only
//! Optional Android input generator. No physical block target. Use one new,
//! sparse, F2FS-backed regular file for the preboot dirty-write experiment.
//! The actual /data remains mounted by Android throughout. Only a chroot in
//! a private namespace can see the lab as /data.
#[path = "native_power.rs"]
mod native_power;
pub(crate) use native_power::native_case;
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
fn bind(env: &str, src: &str, to: &str) -> Result<()> {
    let target = format!("{env}{to}");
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
fn isolate(env: &str, path: &str) -> Result<()> {
    mount("tmpfs", env, "tmpfs", "mode=0700,size=16m")?;
    fs::DirBuilder::new()
        .mode(0o700)
        .create(format!("{env}/dev"))?;
    bind(env, path, LOOP)?;
    bind(env, "/dev/urandom", "/dev/urandom")?;
    // SAFETY: both mount targets are fixed, root-owned test directories.
    let jail = CString::new(env).unwrap();
    call(unsafe { libc::chroot(jail.as_ptr()) })?;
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
    let device = attach(&disk, ENV)?;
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

fn attach(disk: &File, env: &str) -> Result<File> {
    private_namespace().ctx("mount namespace")?;
    let (device, path) = loop_device(disk).ctx("4 KiB loop")?;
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
    isolate(env, &path).ctx("private Android test root")?;
    ensure(
        fs::metadata(LOOP).ctx("bound loop path")?.rdev() == st.rdev(),
        "device changed",
    )?;
    mount(LOOP, TOP, "btrfs", "subvolid=5,notreelog").ctx("mount disposable top")?;
    Ok(device)
}

// Only the isolated Canopy Power test installation. It is deliberately
// impossible to supply a partition or a different Android package here.
const POWER: &str = "/data/user_de/0/io.github.csbxd.canopy.power/files/power";
pub(super) fn local(hold: Option<u32>) -> Result<Value> {
    use crate::{
        recovery::run_at,
        recovery_sample::{check_snapshot, verify},
        restart_data::*,
        sys::{Fd, u64at},
        volume::{Volume, hex},
    };
    use std::os::unix::fs::FileExt;
    ensure(
        unsafe { libc::geteuid() } == 0
            && std::process::id() != 1
            && fs::read_to_string("/proc/sys/kernel/osrelease")?.trim()
                == "5.10.276-android12-9-o-ds",
        "requires the RMX3701 test kernel",
    )?;
    check_private(BASE)?;
    check_private(ENV)?;
    ensure(
        fs::read(format!("{BASE}/fixture"))? == b"Canopy same-file native test 1\n"
            && fs::read_dir(ENV)?.next().is_none()
            && fs::canonicalize(BASE)? == Path::new(BASE),
        "wrong test directory",
    )?;
    let folder = fs::symlink_metadata(POWER)?;
    ensure(
        fs::canonicalize(POWER)? == Path::new(POWER)
            && folder.is_dir()
            && (10000..20000).contains(&folder.uid())
            && folder.mode() & 0o077 == 0,
        "expected private app directory",
    )?;
    let dir = File::open(POWER)?;
    dir.try_lock().map_err(|_| bad("app is busy"))?;
    let open = |name: &str, write: bool| -> Result<File> {
        let f = File::options()
            .read(true)
            .write(write)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(format!("{POWER}/{name}"))?;
        let m = f.metadata()?;
        ensure(
            m.uid() == folder.uid()
                && m.dev() == folder.dev()
                && m.mode() & 0o077 == 0
                && m.is_file()
                && m.nlink() == 1,
            "unexpected lab file",
        )?;
        Ok(f)
    };
    let mut state = Vec::new();
    open("journal.json", false)?
        .take(65537)
        .read_to_end(&mut state)?;
    ensure(state.len() <= 65536, "large app journal")?;
    let j: Value = serde_json::from_slice(&state)?;
    let file = open("volume.raw", true)?;
    file.try_lock().map_err(|_| bad("test volume in use"))?;
    let m = file.metadata()?;
    ensure(
        m.len() == sparse::SIZE
            && m.len() == j["disk_bytes"]
            && m.ino() == j["inode"]
            && j["schema"] == 1,
        "app identity changed",
    )?;
    let mut sb = [0u8; 4096];
    file.read_exact_at(&mut sb, 65536)?;
    ensure(
        &sb[64..72] == b"_BHRfS_M"
            && &sb[299..310] == b"CANOPY_LAB\0"
            && u64at(&sb, 112) == sparse::SIZE
            && u64at(&sb, 136) == 1
            && hex(&sb[32..48]) == j["fsid"],
        "unexpected superblock",
    )?;
    if let Some(n) = hold {
        ensure(
            n > 0
                && j["armed_boot"] == n
                && j["status"] == "armed"
                && j["cut"]["fsid"] == j["fsid"]
                && j["cut"]["committed"] == 256
                && j["cut"]["visible"] == 257,
            "app did not explicitly prepare this boot",
        )?;
    }
    let device = attach(&file, ENV)?;
    let before = run_at(TOP, "/data", &["status"], |_| {})?;
    let v = Volume::open(Fd::root(TOP)?, None, true)?;
    let (_, saved) = check_snapshot(&v)?;
    ensure(
        saved.id == 257
            && hex(&saved.origin) == j["original"]
            && before["snapshots"][0]["label"] == "power-baseline"
            && hex(&v.top.fsid()?) == j["fsid"],
        "snapshot mismatch",
    )?;
    let active = v.data.info()?;
    let version = if active.uuid == saved.origin { 2 } else { 3 };
    verify(&v.data, version)?;
    let health = trial::healthy(&v)?;
    if hold.is_some() {
        ensure(
            j["cut"]["active"] == active.id
                && ((version == 2 && j["kind"] == "ordinary")
                    || (version == 3
                        && j["kind"] == "trial"
                        && before["decision"]["phase"] == "testing")),
            "wrong active volume",
        )?;
    }
    mount(LOOP, "/data", "btrfs", "subvol=@userdata,notreelog")?;
    let data = Fd::root("/data")?;
    ensure(
        data.info()?.uuid == active.uuid && data.fsid()? == v.data.fsid()?,
        "mounted identity mismatch",
    )?;
    let mut report = json!({"type":"native-arm64-loop","schema":1,"logical_block":4096,"direct_io":true,
      "device_inode":m.ino(),"fsid":j["fsid"],"boot":hold,"active":active.id,"version":version,
      "stored":stored(&data)?,"health":health,"android_data_replaced":false});
    if let Some(n) = hold {
        let user = data.dir("user")?;
        mark(&data, n)?;
        update(&user, "ledger", &ledger(RECORDS), true)?;
        data.sync_fs()?;
        let proof = witness(&data)?;
        ensure(
            proof["boot_count"] == n && stored(&data)? == RECORDS,
            "committed data not readable",
        )?;
        update(&user, "ledger", &ledger(RECORDS + 1), false)?;
        ensure(
            stored(&data)? == RECORDS + 1,
            "dirty replacement not visible",
        )?;
        report["kernel_commit"] = proof;
        report["visible"] = json!(RECORDS + 1);
        report["dirty"] = json!(true);
        report["mounted"] = json!(true);
        println!("CANOPY_NATIVE_READY {report}");
        std::io::stdout().flush()?;
        // The tool contains no reboot or power-control operation. If the
        // operator takes no action, cleanly unmount after this short window.
        std::thread::sleep(std::time::Duration::from_secs(15));
        report["dirty"] = json!(false);
        report["mounted"] = json!(false);
    }
    drop(data);
    drop(v);
    umount("/data")?;
    umount(TOP)?;
    drop(device);
    file.sync_all()?;
    Ok(report)
}
