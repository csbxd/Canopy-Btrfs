// SPDX-License-Identifier: GPL-2.0-only
//! Read-only checks for the enrolled RMX3701. Use the existing Android
//! userdata mapping for filesystem geometry. Never obtain encryption keys.
use super::*;
use canopy::{
    boot_observation, f2fs_check,
    split::{PROFILE, START, STAT_BLOCKS},
};
use std::os::unix::fs::FileTypeExt;

pub struct Profile {
    pub k: u32,
    pub seq: u64,
    pub prev: u32,
    pub observer: Value,
    pub dm: String,
    pub free: u64,
}
fn prop(key: &str) -> Result<String> {
    tool("/system/bin/getprop", &[key])
}
fn one(parent: &str, name: &str) -> Result<()> {
    let mut ids = fs::read_dir(parent)?;
    require(
        ids.next()
            .transpose()?
            .is_some_and(|e| e.file_name() == name)
            && ids.next().is_none(),
        "unexpected block dependency",
    )
}
fn numeric(path: &str, n: u64) -> Result<()> {
    require(text(path)? == n.to_string(), "profile capacity mismatch")
}
fn base() -> Result<()> {
    require(
        cfg!(target_os = "android") && unsafe { libc::geteuid() } == 0,
        "authorized Android root required",
    )?;
    for (key, expected) in [
        ("ro.product.model", "RMX3701"),
        ("ro.build.display.id", PROFILE),
        ("ro.boot.slot_suffix", "_a"),
        ("ro.crypto.state", "encrypted"),
        ("ro.crypto.type", "file"),
        ("ro.crypto.metadata.enabled", "true"),
    ] {
        require(prop(key)? == expected, "unmatched storage profile")?;
    }
    require(
        text("/sys/fs/selinux/enforce")? == "1"
            && text("/proc/sys/kernel/osrelease")? == "5.10.276-android12-9-o-ds",
        "unverified kernel environment",
    )?;
    require(
        fs::canonicalize("/dev/block/bootdevice/by-name/userdata")? == Path::new(RAW)
            && fs::symlink_metadata(RAW)?.file_type().is_block_device()
            && text("/sys/class/block/sda14/dev")? == "8:14"
            && text("/sys/class/block/sda/queue/logical_block_size")? == "4096",
        "physical userdata mismatch",
    )?;
    numeric("/sys/class/block/sda14/start", START / 512)?;
    numeric("/sys/class/block/sda/size", 1_991_671_808)?;
    require(
        text("/proc/filesystems")?
            .lines()
            .any(|l| l.split_ascii_whitespace().last() == Some("btrfs")),
        "missing kernel Btrfs",
    )?;
    Ok(())
}

pub fn stats() -> Result<(u64, u64)> {
    let mut s = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: statfs fills in the entire structure on success.
    sys(unsafe { libc::statfs(c"/data".as_ptr(), s.as_mut_ptr()) })?;
    let s = unsafe { s.assume_init() };
    require(
        s.f_type == 0xf2f52010
            && s.f_bsize == BLOCK
            && s.f_bavail <= s.f_bfree
            && s.f_bfree <= s.f_blocks,
        "unexpected /data type or counters",
    )?;
    Ok((s.f_blocks + 512, s.f_bavail * BLOCK))
}
pub fn expected(k: u32) -> u64 {
    Layout::new(u64::from(k)).unwrap().projected_f2fs() / BLOCK
}
fn read32(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(b[i..i + 4].try_into().unwrap())
}
pub fn confirm_size(dm: &str, k: u32, strict: bool) -> Result<usize> {
    // Buffered block reads may still see the previous F2FS checkpoint.
    let dev = f2fs_check::direct(dm)?;
    let a = f2fs_check::geometry(&dev, 0)?;
    let b = f2fs_check::geometry(&dev, 1)?;
    let n = if k == 0 { 0 } else { k * 512 + 1 };
    let main = 478107 - n;
    require(
        a == b
            && read32(&a, 0) == 0xf2f52010
            && read32(&a, 8) == 12
            && read32(&a, 12) == 0
            && read32(&a, 16) == 12
            && read32(&a, 20) == 9
            && read32(&a, 24) == 1
            && read32(&a, 28) == 1
            && u64::from_le_bytes(a[36..44].try_into().unwrap()) == expected(k)
            && read32(&a, 44) == main
            && read32(&a, 48) == main + 1058
            && read32(&a, 52) == 2
            && read32(&a, 56) == 36
            && read32(&a, 60) == 84
            && read32(&a, 64) == 936
            && read32(&a, 68) == main
            && read32(&a, 72) == 512
            && read32(&a, 92) == 542208
            && stats()?.0 == expected(k),
        "F2FS superblock sizes or live capacity disagree",
    )?;
    let packs = f2fs_check::checkpoints(&dev)?;
    let good = packs
        .iter()
        .flatten()
        .filter(|p| {
            p.flags & 0x5818 == 0
                && p.user_blocks == u64::from(main - 722) * 512
                && p.valid_blocks <= p.user_blocks
        })
        .count();
    require(
        good >= if strict { 2 } else { 1 },
        "checkpoint validation failed",
    )?;
    Ok(good)
}
pub fn inspect() -> Result<Profile> {
    base()?;
    let obs = boot_observation::read()?;
    require(obs["needsReview"] == false, "F2FS needs review")?;
    let k = obs["active"].as_u64().unwrap() as u32;
    let seq = obs["sequence"].as_u64().unwrap();
    let prev = obs["previous"].as_u64().unwrap() as u32;
    let size = Layout::new(k.into()).unwrap().f2fs_bytes();
    numeric("/sys/class/block/sda14/size", size / 512)?;
    let dm = fs::canonicalize("/dev/block/mapper/userdata")?;
    let name = dm
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| bad("missing dm name"))?;
    require(
        name.strip_prefix("dm-")
            .is_some_and(|s| s.parse::<u32>().is_ok())
            && text(&format!("/sys/class/block/{name}/dm/name"))? == "userdata",
        "wrong Android data map",
    )?;
    one(&format!("/sys/class/block/{name}/slaves"), "sda14")?;
    one("/sys/class/block/sda14/holders", name)?;
    numeric(&format!("/sys/class/block/{name}/size"), size / 512)?;
    let dm = format!("/dev/block/{name}");
    require(
        text("/proc/1/mounts")?
            .lines()
            .any(|l| l.starts_with(&format!("{dm} /data f2fs rw,")) && l.contains(",inlinecrypt,")),
        "missing native inlinecrypt path",
    )?;
    let (nb, free) = stats()?;
    require(
        nb == expected(k) && nb <= STAT_BLOCKS + 512,
        "unsupported live F2FS geometry",
    )?;
    if k == 0 {
        require(
            !Path::new("/sys/class/block/sda15").try_exists()?,
            "unexpected tail holder",
        )?;
    } else {
        let (live, all) = pool_map::inspect()?;
        require(
            all && obs["unanimous"] == true
                && live
                    == Boundary {
                        sequence: seq,
                        previous: prev,
                        active: k,
                    },
            "incomplete boundary or stale boot",
        )?;
    }
    Ok(Profile {
        k,
        seq,
        prev,
        dm,
        free,
        observer: obs,
    })
}
pub fn probe() -> Result<Value> {
    let p = inspect()?;
    let good = confirm_size(&p.dm, p.k, false)?;
    let mut v = p.observer;
    v["validCheckpointPairs"] = json!(good);
    v["availableBytes"] = json!(p.free);
    v["expectedBlocks"] = json!(expected(p.k));
    Ok(v)
}
pub fn eligible(p: &Profile) -> Result<()> {
    require(
        p.observer["kind"] == "split-capable"
            && prop("sys.boot_completed")? == "1"
            && prop("sys.user.0.ce_available")? == "true"
            && prop("ro.boot.slot_suffix")? == "_a",
        "need enrolled running kernel and unlocked user",
    )?;
    require(
        text("/sys/class/power_supply/battery/capacity")?
            .parse::<u32>()
            .is_ok_and(|n| n >= 50)
            && text("/sys/class/power_supply/battery/temp")?
                .parse::<i32>()
                .is_ok_and(|n| (0..400).contains(&n)),
        "battery state unsuitable",
    )?;
    require(
        Path::new("/data/adb/modules/rmx3700_screen_fix/service.sh").is_file()
            && !Path::new("/data/adb/modules/rmx3700_screen_fix/disable").try_exists()?
            && !Path::new("/data/adb/modules/rmx3700_screen_fix/remove").try_exists()?,
        "check screen module",
    )?;
    let bootctl = "/data/adb/ksu/bin/bootctl";
    require(
        tool(bootctl, &["get-current-slot"])? == "0"
            && tool(bootctl, &["get-active-boot-slot"])? == "0"
            && tool(bootctl, &["get-snapshot-merge-status"])? == "none",
        "inactive slot or update pending",
    )?;
    tool(bootctl, &["is-slot-marked-successful", "0"])?;
    let pin = text(&format!("{BASE}/verified-boot.sha256"))?;
    let actual = tool("/system/bin/sha256sum", &["/dev/block/by-name/boot_a"])?;
    require(
        pin.len() == 64
            && pin.bytes().all(|x| x.is_ascii_hexdigit())
            && actual.split_whitespace().next() == Some(&pin),
        "boot image no longer matches enrollment",
    )?;
    confirm_size(&p.dm, p.k, true)?;
    Ok(())
}
