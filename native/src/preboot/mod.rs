// SPDX-License-Identifier: GPL-2.0-only
//! A temporary rdinit storage test. The Android /init file and its arguments
//! are left in place. Only the child gets the lab mounts and synthetic root.
//! There is no device selector, script interpreter, network or physical disk.
mod ordinary;
mod sparse;
mod trial;
use crate::{
    lab::{mount, private_namespace, umount},
    recovery_sample::ensure,
    sys::{Context, bad},
};
use serde_json::{Value, json};
use std::{
    ffi::CString,
    fs::{self, File, OpenOptions},
    io::{Error, Read, Result},
    os::unix::{
        fs::{FileExt, OpenOptionsExt},
        io::AsRawFd,
        process::CommandExt,
    },
    path::Path,
    process::Command,
    time::{Duration, Instant},
};

const TOP: &str = "/mnt/canopy";
const LOOP: &str = "/dev/loop0";
const RAM: &str = "/dev/ram15";
const LAB: &str = "/canopy-lab";
const RELEASE: &str = "5.10.276-android12-9-o-ds";
const INPUT: &str = "/canopy-lab/volume.sparse";

fn call(v: i32) -> Result<()> {
    if v < 0 {
        Err(Error::last_os_error())
    } else {
        Ok(())
    }
}
fn millis() -> u64 {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: t is writable. The clock measures time from this kernel boot.
    unsafe {
        libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut t);
    }
    (t.tv_sec * 1000 + t.tv_nsec / 1_000_000) as u64
}
fn block(path: &str, major: u32, minor: u32) -> Result<()> {
    let name = CString::new(path).unwrap();
    // SAFETY: private empty tmpfs. The only nodes made here are loop0 and
    // ram15. No devtmpfs mount exposes physical partitions to the worker.
    call(unsafe {
        libc::mknod(
            name.as_ptr(),
            libc::S_IFBLK | 0o600,
            libc::makedev(major, minor),
        )
    })
}
fn empty_data(table: &str) -> bool {
    !table.is_empty()
        && table.lines().all(|l| {
            l.split_whitespace()
                .nth(4)
                .is_some_and(|m| m != "/data" && !m.starts_with("/data/"))
        })
}
fn private_root() -> Result<()> {
    private_namespace()?;
    mount("tmpfs", LAB, "tmpfs", "mode=0700,size=96m")?;
    fs::create_dir("/canopy-lab/proc")?;
    mount("proc", "/canopy-lab/proc", "proc", "")?;
    let parent = fs::read_to_string("/canopy-lab/proc/1/mountinfo")?;
    ensure(empty_data(&parent), "Android already mounted data")?;
    let release = fs::read_to_string("/canopy-lab/proc/sys/kernel/osrelease")?;
    ensure(release.trim() == RELEASE, "unexpected kernel build")?;
    // SAFETY: confine this single-threaded child to a fresh memory filesystem.
    // The parent keeps the Android root, path to /init and mount namespace.
    call(unsafe { libc::chroot(c"/canopy-lab".as_ptr()) })?;
    std::env::set_current_dir("/")?;
    for path in ["/sys", "/dev", "/mnt", TOP, "/data"] {
        fs::create_dir(path)?;
    }
    mount("sysfs", "/sys", "sysfs", "")?;
    for (name, number) in [("loop0", "7:0"), ("ram15", "1:15")] {
        let link = fs::canonicalize(format!("/sys/dev/block/{number}"))?;
        ensure(
            link == Path::new(&format!("/sys/devices/virtual/block/{name}")),
            "not a virtual disk",
        )?;
    }
    ensure(
        fs::read_to_string("/sys/block/ram15/size")?.trim() == "16384"
            && fs::read_to_string("/sys/block/ram15/stat")?
                .split_whitespace()
                .nth(4)
                == Some("0")
            && fs::read_to_string("/sys/block/loop0/size")?.trim() == "0",
        "busy or unexpected lab device",
    )?;
    // Standard character device used for unique snapshot names.
    call(unsafe {
        libc::mknod(
            c"/dev/urandom".as_ptr(),
            libc::S_IFCHR | 0o400,
            libc::makedev(1, 9),
        )
    })?;
    block(RAM, 1, 15)?;
    block(LOOP, 7, 0)
}

fn attach(file: &File) -> Result<File> {
    let dev = OpenOptions::new().read(true).write(true).open(LOOP)?;
    let mut cfg = [0u64; 38];
    cfg[0] = file.as_raw_fd() as u64 | (4096u64 << 32);
    cfg[7] = 4u64 << 32; // LO_FLAGS_AUTOCLEAR. tmpfs does not need direct I/O.
    // SAFETY: struct loop_config, containing only the private tmpfs file.
    call(unsafe { libc::ioctl(dev.as_raw_fd(), 0x4c0a as _, cfg.as_ptr()) })?;
    ensure(
        fs::read_to_string("/sys/block/loop0/queue/logical_block_size")?.trim() == "4096"
            && fs::read_to_string("/sys/block/loop0/size")?.trim()
                == (sparse::SIZE / 512).to_string(),
        "unexpected loop geometry",
    )?;
    File::open(LOOP)
}

fn experiment(round: &str, bytes: &[u8]) -> Result<(Value, Vec<u8>)> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open("/volume")?;
    sparse::unpack(bytes, &file).ctx("restore sparse pages")?;
    let dev = attach(&file).ctx("configure loop0")?;
    mount(LOOP, TOP, "btrfs", "subvolid=5,notreelog").ctx("mount management root")?;
    let (mut result, image) = trial::exercise(round, &file)?;
    ensure(
        empty_data(&fs::read_to_string("/proc/self/mountinfo")?),
        "fixture still mounted",
    )?;
    umount(TOP)?;
    drop(dev);
    ensure(
        fs::read_to_string("/sys/block/loop0/size")?.trim() == "0",
        "loop not released",
    )?;
    let output = match image {
        Some(copy) => copy,
        None => sparse::pack(&file).ctx("capture clean loop")?,
    };
    result["loop_released"] = json!(true);
    Ok((result, output))
}

fn worker() -> Result<()> {
    let start = millis();
    let round = fs::read_to_string("/canopy-lab/round")?;
    let round = round.trim();
    ensure(trial::ROUNDS.contains(&round), "unrecognized boot test")?;
    let mut source = Vec::new();
    File::open(INPUT)?
        .take(sparse::ROOM as u64 + 1)
        .read_to_end(&mut source)?;
    private_root().ctx("isolate")?;
    let ram = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_EXCL | libc::O_NOFOLLOW)
        .open(RAM)?;
    let mut page = [0u8; sparse::PAGE];
    ram.read_exact_at(&mut page, 0)?;
    ensure(page.iter().all(|&v| v == 0), "occupied RAM report")?;
    let (out, image) = match experiment(round, &source) {
        Ok((v, i)) => (v, i),
        Err(e) => (json!({"error":e.to_string()}), vec![]),
    };
    ensure(image.len() <= sparse::ROOM, "report too large")?;
    let record = json!({"schema":"canopy-rdinit-1","round":round,"from_ms":start,"to_ms":millis(),
        "kernel":RELEASE,"android_data_mounted_before":false,"scope":"private tmpfs loop",
        "disk_bytes":sparse::SIZE,"sector_bytes":sparse::PAGE,"input_bytes":source.len(),
        "output_bytes":image.len(),"result":out});
    let json = serde_json::to_vec(&record)?;
    ensure(json.len() < page.len(), "report too long")?;
    page[..json.len()].copy_from_slice(&json);
    // Publish the header last. The ROM can read this RAM disk until reboot.
    ram.write_all_at(&image, sparse::PAGE as u64)?;
    ram.write_all_at(&page, 0)?;
    ram.sync_all()?;
    Ok(())
}

pub(super) fn entry() -> ! {
    if std::process::id() != 1
        || unsafe { libc::geteuid() } != 0
        || std::env::args_os().next().as_deref() != Some(std::ffi::OsStr::new("/canopy-preboot"))
    {
        eprintln!("Temporary ramdisk test only. Requires rdinit=/canopy-preboot.");
        std::process::exit(2);
    }
    let start = Instant::now();
    // SAFETY: PID 1 is single threaded and only waits for its own test child.
    // The worker never execs a command. On failure the real /init still runs.
    let pid = unsafe { libc::fork() };
    if pid == 0 {
        let ok = worker()
            .inspect_err(|e| eprintln!("Canopy rdinit: {e}"))
            .is_ok();
        unsafe { libc::_exit(i32::from(!ok)) }
    }
    if pid > 0 {
        while start.elapsed() < Duration::from_secs(6) {
            let done = unsafe { libc::waitpid(pid, std::ptr::null_mut(), libc::WNOHANG) };
            if done == pid {
                break;
            }
            if done < 0 && Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        if start.elapsed() >= Duration::from_secs(6) {
            // Only address a still-owned child, never a recycled PID.
            if unsafe { libc::waitpid(pid, std::ptr::null_mut(), libc::WNOHANG) } == 0 {
                unsafe {
                    libc::kill(pid, libc::SIGKILL);
                }
            }
        }
    }
    let e = Command::new("/init")
        .args(std::env::args_os().skip(1))
        .exec();
    eprintln!("Cannot start /init: {e}");
    std::process::exit(127)
}
