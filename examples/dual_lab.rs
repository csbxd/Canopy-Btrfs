// SPDX-License-Identifier: GPL-2.0-only
//! PID 1 in a dedicated QEMU initrd only. A fresh in-RAM sparse regular file
//! and an auto-clearing loop device are the only possible filesystem inputs.
#[path = "split/paired.rs"]
mod paired;
use canopy::split::{BLOCK, Layout, SECTION, SIZE, STAT_BLOCKS};
use serde_json::{Value, json};
use std::{
    ffi::CString,
    fs::{self, File, OpenOptions},
    io::{self, Result},
    os::{
        fd::AsRawFd,
        unix::fs::{FileExt, FileTypeExt},
    },
    path::Path,
};
fn check(ok: bool, reason: &'static str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(io::Error::other(reason))
    }
}
fn sys(n: libc::c_int) -> Result<()> {
    if n < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
fn mount(src: &str, to: &str, fs: &str, options: &str) -> Result<()> {
    let (a, b, c, d) = (
        CString::new(src)?,
        CString::new(to)?,
        CString::new(fs)?,
        CString::new(options)?,
    );
    // SAFETY: the four NUL-terminated arguments live until the call returns.
    sys(unsafe {
        libc::mount(
            a.as_ptr(),
            b.as_ptr(),
            c.as_ptr(),
            libc::MS_NOSUID | libc::MS_NOATIME,
            d.as_ptr().cast(),
        )
    })
}
fn attach(image: &File, limit: u64) -> Result<File> {
    check(
        image.metadata()?.is_file() && image.metadata()?.len() == SIZE && limit <= SIZE,
        "regular image",
    )?;
    let node = "/dev/loop0";
    check(
        fs::symlink_metadata(node)?.file_type().is_block_device(),
        "no guest loop0",
    )?;
    let dev = OpenOptions::new().read(true).write(true).open(node)?;
    let mut cfg = [0u64; 38];
    cfg[0] = image.as_raw_fd() as u64 | BLOCK << 32;
    cfg[5] = limit;
    cfg[7] = 4u64 << 32; // autoclear
    // SAFETY: a full linux/loop.h loop_config for a new guest-only association.
    sys(unsafe { libc::ioctl(dev.as_raw_fd(), 0x4c0a as _, cfg.as_ptr()) })?;
    check(
        fs::read_to_string("/sys/class/block/loop0/size")?.trim() == (limit / 512).to_string(),
        "loop capacity",
    )?;
    File::open(node)
}
fn prepare() -> Result<File> {
    let block = fs::read("/lab/canopy-synthetic-only")?;
    check(
        !block.is_empty() && block.len().is_multiple_of(4104) && block.len() <= 8 << 20,
        "seed",
    )?;
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open("/lab/sparse")?;
    f.set_len(SIZE)?;
    for chunk in block.as_chunks::<4104>().0 {
        let pos = u64::from_le_bytes(chunk[0..8].try_into().unwrap());
        check(pos.is_multiple_of(BLOCK) && pos < SIZE, "seed extent")?;
        f.write_all_at(&chunk[8..], pos)?;
    }
    f.sync_all()?;
    Ok(f)
}
fn read_sb(dev: &File) -> Result<u64> {
    let (mut a, mut b) = ([0u8; 96], [0u8; 96]);
    dev.read_exact_at(&mut a, 1024)?;
    dev.read_exact_at(&mut b, 5120)?;
    check(
        a == b && a[..4] == 0xf2f52010u32.to_le_bytes(),
        "superblock pair",
    )?;
    Ok(u64::from_le_bytes(a[36..44].try_into().unwrap()))
}
fn stats() -> Result<(u64, u64)> {
    let mut st = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: statfs fully initializes this structure on success.
    sys(unsafe { libc::statfs(c"/data".as_ptr(), st.as_mut_ptr()) })?;
    let st = unsafe { st.assume_init() };
    check(
        st.f_type as u64 == 0xf2f52010 && st.f_bsize == 4096,
        "live f2fs",
    )?;
    Ok((st.f_blocks, st.f_bavail))
}
fn unmount() -> Result<()> {
    // SAFETY: fixed NUL-terminated guest directory.
    sys(unsafe { libc::umount2(c"/data".as_ptr(), 0) })
}
fn mount_data() -> Result<()> {
    mount(
        "/dev/loop0",
        "/data",
        "f2fs",
        "background_gc=off,nodiscard,reserve_root=32768,resgid=1065",
    )
}
fn markers(f: &File, stage: &str) -> Result<usize> {
    let c = canopy::f2fs_check::checkpoints(f)?;
    let n = c.iter().flatten().count();
    println!(
        "CANOPY_CP {stage} valid={n} flags={:?}",
        c.map(|p| p.map(|p| p.flags))
    );
    check(
        c.iter().flatten().all(|p| p.flags & 0x4018 == 0),
        "checkpoint error state",
    )?;
    Ok(n)
}
/// Optional comparison using the owner's locally supplied Android userspace.
/// These tools and dependencies are not redistributed with the project.
fn grow_trial(image: &File, old_size: u64, sentinel: &[u8]) -> Result<Value> {
    if !Path::new("/system/bin/resize.f2fs").exists() {
        return Ok(Value::Null);
    }
    use std::process::Command;
    let next = Layout::new(255).unwrap();
    let dev = attach(image, next.f2fs_bytes())?;
    let run = |tool: &str, args: &[&str]| -> Result<i32> {
        println!("CANOPY_STEP {tool} {args:?}");
        let result = Command::new(tool)
            .args(args)
            .env("LD_LIBRARY_PATH", "/system/lib64/bootstrap:/system/lib64")
            .env("ANDROID_ROOT", "/system")
            .env("ANDROID_DATA", "/data")
            .status()?;
        println!("CANOPY_STEP {tool} {result}");
        Ok(result.code().unwrap_or(-1))
    };
    let capacity = |label: &str| {
        let mut st = std::mem::MaybeUninit::<libc::statfs>::uninit();
        if unsafe { libc::statfs(c"/lab".as_ptr(), st.as_mut_ptr()) } == 0 {
            let st = unsafe { st.assume_init() };
            println!(
                "CANOPY_SPACE {label} free={} blocks={}",
                st.f_bavail, st.f_blocks
            );
        }
    };
    capacity("initial");
    let status = run(
        "/system/bin/fsck.f2fs",
        &["-a", "-c", "10000", "--debug-cache", "/dev/loop0"],
    )?;
    check(status == 0, "check refused")?;
    let checked = read_sb(&dev)?;
    let resize = if checked == old_size {
        let strategy = if Path::new("/lab/regular-grow").is_file() {
            vec!["/dev/loop0"]
        } else {
            vec!["-s", "/dev/loop0"]
        };
        Some(run("/system/bin/resize.f2fs", &strategy)?)
    } else {
        None
    };
    capacity("after-resize");
    check(resize.is_none_or(|v| v == 0), "resize tool failed")?;
    let grown = read_sb(&dev)?;
    println!(
        "CANOPY_STEP expanded old={old_size} checked={checked} current={grown} max={}",
        next.f2fs_bytes() / BLOCK
    );
    check(
        grown > old_size && grown <= next.f2fs_bytes() / BLOCK,
        "growth overflow",
    )?;
    let before_mount = markers(&dev, "after-resize")?;
    check(before_mount > 0, "no valid checkpoint")?;
    mount_data()?;
    let new_stats = stats()?;
    check(
        fs::read("/data/committed")? == sentinel && fs::read("/data/new")? == b"after resize",
        "missing data after growth",
    )?;
    fs::write("/data/returned", b"one gib")?;
    File::open("/data/returned")?.sync_all()?;
    sys(unsafe { libc::syncfs(File::open("/data")?.as_raw_fd()) })?;
    unmount()?;
    drop(dev);
    let dev = attach(image, next.f2fs_bytes())?;
    check(read_sb(&dev)? == grown, "second remount size change")?;
    let polished = markers(&dev, "after-writable-remount")?;
    check(polished == 2, "redundancy did not return")?;
    mount_data()?;
    let back = Layout::new(256).unwrap();
    let request = back.f2fs_bytes() / SECTION * (SECTION / BLOCK);
    let root = File::open("/data")?;
    // SAFETY: the test VM only, using the same mounted directory and __u64.
    sys(unsafe { libc::ioctl(root.as_raw_fd(), 0x4008f510 as _, &request) })?;
    sys(unsafe { libc::syncfs(root.as_raw_fd()) })?;
    drop(root);
    unmount()?;
    drop(dev);
    let dev = attach(image, next.f2fs_bytes())?;
    let again = read_sb(&dev)?;
    let healthy = markers(&dev, "return-256")?;
    check(
        healthy == 2
            && again * BLOCK <= back.f2fs_bytes()
            && back.f2fs_bytes() - again * BLOCK < SECTION,
        "unsafe boundary after second shrink",
    )?;
    drop(dev);
    let dev = attach(image, back.f2fs_bytes())?;
    mount_data()?;
    check(
        fs::read("/data/committed")? == sentinel
            && fs::read("/data/new")? == b"after resize"
            && fs::read("/data/returned")? == b"one gib",
        "round-trip data",
    )?;
    unmount()?;
    check(
        read_sb(&dev)? == again && markers(&dev, "verified")? == 2,
        "unstable after remount",
    )?;
    Ok(
        json!({"afterCheckBlocks":checked,"immediatePacks":before_mount,
        "afterRemountPacks":polished,"returnedBlocks":again,"returnedPacks":healthy,"returnedDataVerified":true,"resizeExit":resize,"newBlocks":grown,
      "newBytes":next.f2fs_bytes(),"available":new_stats.1,"dataVerified":true,"extended":grown>old_size}),
    )
}

fn trial() -> Result<Value> {
    mount("devtmpfs", "/dev", "devtmpfs", "")?;
    mount("proc", "/proc", "proc", "")?;
    mount("sysfs", "/sys", "sysfs", "")?;
    check(
        fs::read_to_string("/proc/cmdline")?
            .split_whitespace()
            .any(|v| v == "canopy_lab=synthetic")
            && !Path::new("/sys/class/block/sda").exists(),
        "virtual guest only",
    )?;
    if Path::new("/lab/paired").is_file() {
        return paired::run();
    }
    let image = prepare()?;
    let dev = attach(&image, SIZE)?;
    check(read_sb(&dev)? == SIZE / BLOCK, "unexpected geometry")?;
    println!("CANOPY_STEP mount");
    mount_data()?;
    let mut sentinel = Vec::new();
    for n in 0..256u32 {
        sentinel.extend_from_slice(&n.to_le_bytes().repeat(1024));
    }
    fs::write("/data/committed", &sentinel)?;
    File::open("/data/committed")?.sync_all()?;
    let root = File::open("/data")?;
    sys(unsafe { libc::syncfs(root.as_raw_fd()) })?;
    let before = stats()?;
    check(before.0 == STAT_BLOCKS, "initial stats")?;
    let layout = Layout::new(256).unwrap();
    let request = layout.f2fs_bytes() / SECTION * (SECTION / BLOCK);
    println!("CANOPY_STEP shrink request={request} old={}", before.0);
    // SAFETY: the F2FS_IOC_RESIZE_FS pointer is a live __u64. The only
    // possible directory is on the disposable RAM image created above.
    sys(unsafe { libc::ioctl(root.as_raw_fd(), 0x4008f510 as _, &request) })?;
    sys(unsafe { libc::syncfs(root.as_raw_fd()) })?;
    let after = stats()?;
    drop(root);
    println!(
        "CANOPY_STEP shrunk blocks={} available={}",
        after.0, after.1
    );
    unmount()?;
    let size = read_sb(&dev)?;
    check(
        size == layout.projected_f2fs() / BLOCK && size * BLOCK <= layout.f2fs_bytes(),
        "unexpected shrink result",
    )?;
    check(markers(&dev, "first-shrink")? == 2, "shrink checkpoints")?;
    drop(dev);
    let dev = attach(&image, layout.f2fs_bytes())?;
    println!("CANOPY_STEP remount blocks={size}");
    mount_data()?;
    let reopened = stats()?;
    check(
        reopened.0 == size - 512 && fs::read("/data/committed")? == sentinel,
        "data or size",
    )?;
    fs::write("/data/new", b"after resize")?;
    File::open("/data/new")?.sync_all()?;
    unmount()?;
    check(read_sb(&dev)? == size, "remount size change")?;
    drop(dev);
    let growth = grow_trial(&image, size, &sentinel)?;
    Ok(
        json!({"growth":growth,"kind":"synthetic-unencrypted-f2fs","kernel":fs::read_to_string("/proc/sys/kernel/osrelease")?.trim(),
        "originalBlocks":SIZE/BLOCK,"requestedBlocks":request,"observedBlocks":size,"mappedBytes":layout.f2fs_bytes(),
        "beforeAvailable":before.1,"afterAvailable":after.1,"reopenedAvailable":reopened.1,
        "verifiedRecords":256,"afterRemountWrite":true}),
    )
}
fn main() -> Result<()> {
    check(
        std::process::id() == 1 && Path::new("/lab/canopy-synthetic-only").is_file(),
        "QEMU initrd only",
    )?;
    match trial() {
        Ok(v) => println!("CANOPY_RESULT {v}"),
        Err(e) => println!("CANOPY_FAIL {e:?}"),
    }
    // Only PID 1 in the test VM reaches this point.
    unsafe { libc::reboot(libc::RB_POWER_OFF) };
    Ok(())
}
