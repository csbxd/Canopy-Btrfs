// SPDX-License-Identifier: GPL-2.0-only
//! Storage coordinator for a ROM with an already mounted, exclusive Btrfs
//! top level. A successful decision can be read by a *new process* during a
//! mount retry. Without the volatile receipt a pending attempt fails closed.
//! This module never interprets Android policy, opens a block device, mounts
//! anything, formats storage or treats a mount as user acceptance.
use crate::{
    btrfs::DATA,
    recovery::run_at,
    sys::*,
    volume::{Volume, hex, try_existing},
};
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Result, Write},
};

const TOP: &str = "/mnt/canopy";
const LIVE: &str = "/data";
const MEMORY: &str = "canopy-startup";
const PENDING: &str = "preparing";
const READY: &str = "selected";
const LIMIT: u64 = 4096;

fn check(ok: bool, why: &'static str) -> Result<()> {
    if ok { Ok(()) } else { Err(bad(why)) }
}

fn runtime(create: bool) -> Result<Fd> {
    if unsafe { libc::geteuid() } != 0 {
        return err(libc::EPERM);
    }
    let dev = Fd::root("/dev")?;
    fn memory(dir: &Fd) -> Result<()> {
        let mut platform = std::mem::MaybeUninit::<libc::statfs>::uninit();
        // SAFETY: live directory and space for a complete struct statfs.
        if unsafe { libc::fstatfs(dir.number(), platform.as_mut_ptr()) } < 0 {
            return Err(std::io::Error::last_os_error());
        }
        let s = unsafe { platform.assume_init() };
        check(s.f_type == 0x01021994, "startup receipt needs tmpfs")
    }
    memory(&dev)?;
    let parent = dev.stat()?;
    check(
        parent.uid == 0 && parent.mode & 0o022 == 0,
        "unexpected /dev permissions",
    )?;
    if create {
        try_existing(dev.mkdir(MEMORY))?;
    }
    let dir = dev.dir(MEMORY)?;
    memory(&dir)?;
    let st = dir.stat()?;
    check(
        st.uid == 0 && st.mode & 0o077 == 0,
        "unexpected volatile directory",
    )?;
    // SAFETY: flock lasts until the only reference to this descriptor is dropped.
    if unsafe { libc::flock(dir.number(), libc::LOCK_EX | libc::LOCK_NB) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(dir)
}

fn read(dir: &Fd) -> Result<Value> {
    check(dir.names(2)? == [READY], "startup decision incomplete")?;
    let receipt = dir.reader(READY)?;
    let st = receipt.stat()?;
    check(
        st.uid == 0 && st.mode & 0o077 == 0 && st.size <= LIMIT,
        "unexpected selection receipt",
    )?;
    let mut bytes = Vec::new();
    receipt.take(LIMIT + 1).read_to_end(&mut bytes)?;
    check(bytes.len() as u64 == st.size, "truncated selection receipt")?;
    let record: Value = serde_json::from_slice(&bytes)?;
    validate(&record)?;
    Ok(record)
}

fn validate(s: &Value) -> Result<()> {
    let phase = &s["decision"]["phase"];
    let ok = match s["action"].as_str() {
        Some("no-trial") => s.get("decision").is_none(),
        Some("try-once") => phase == "testing" && s["trial_active"] == true,
        Some("auto-return" | "original") => phase == "returned" && s["trial_active"] == false,
        Some("accepted") => phase == "accepted" && s["trial_active"] == true,
        _ => false,
    };
    check(
        ok && s["schema"] == 1
            && s["mount_by_name"] == DATA
            && s["formatted"] == false
            && s["default_changed"] == false,
        "invalid startup receipt",
    )
}
fn agree(record: &Value, current: &Value, fsid: &str) -> Result<()> {
    check(
        record["fsid"] == fsid
            && current["mount_options_allow_writes"] == true
            && [
                "active_uuid",
                "active_id",
                "mount_by_name",
                "decision",
                "trial_active",
                "alternate_name",
            ]
            .iter()
            .all(|&key| record.get(key) == current.get(key)),
        "boot selection no longer matches the volume",
    )
}

// Once per boot *and* safe to run again before mounting. A failed selection
// leaves PENDING in tmpfs to prevent another init action from spending a
// second trial. The next boot starts with fresh tmpfs and the Btrfs journal.
pub(crate) fn prepare(mut hook: impl FnMut(&str)) -> Result<Value> {
    // Avoid even creating a temporary directory on an unprovisioned ROM.
    check(
        Fd::root(TOP)?.info()?.id == crate::btrfs::TOP,
        "missing management root",
    )?;
    let dir = runtime(true)?;
    let status = || run_at(TOP, LIVE, &["status"], |_| {});
    let before = status()?;
    check(
        before["mount_options_allow_writes"] == true,
        "unsupported management mount",
    )?;
    let fsid = hex(&Fd::root(TOP)?.fsid()?);
    if !dir.names(2)?.is_empty() {
        let record = read(&dir)?;
        agree(&record, &before, &fsid)?;
        return Ok(record);
    }
    let mut file = dir.create(PENDING)?;
    let mut selection = run_at(TOP, LIVE, &["pre-mount"], &mut hook)?;
    selection["schema"] = json!(1);
    selection["fsid"] = json!(fsid);
    validate(&selection)?;
    let bytes = serde_json::to_vec(&selection)?;
    check(bytes.len() as u64 <= LIMIT, "decision too large")?;
    file.write_all(&bytes)?;
    file.sync_file()?;
    drop(file);
    hook("before-boot-receipt");
    dir.rename(PENDING, READY, 1)?;
    let record = read(&dir)?;
    check(record == selection, "startup readback mismatch")?;
    agree(&record, &status()?, &fsid)?;
    Ok(record)
}

fn mounts(table: &str, expected_id: u64) -> Result<()> {
    let mut top = 0;
    let mut active = 0;
    for line in table.lines() {
        let (a, b) = line
            .split_once(" - ")
            .ok_or_else(|| bad("missing mount fields"))?;
        let mut parts = a.split_whitespace().skip(3);
        let root = parts.next().unwrap_or_default();
        let to = parts.next().ok_or_else(|| bad("missing mount target"))?;
        let mode = parts.next().unwrap_or_default();
        if to.starts_with("/data/") || to.starts_with("/mnt/canopy/") {
            return Err(bad("late verification after submounts"));
        }
        if !matches!(to, TOP | LIVE) {
            continue;
        }
        let mut tail = b.split_whitespace();
        let kind = tail.next();
        let opts = tail.nth(1).unwrap_or_default();
        let has = |o: &str| opts.split(',').any(|v| v == o);
        check(
            kind == Some("btrfs")
                && mode.split(',').any(|v| v == "rw")
                && has("rw")
                && has("notreelog")
                && !["nobarrier", "nologreplay", "norecovery", "ro"]
                    .iter()
                    .any(|o| has(o)),
            "unexpected live mount options",
        )?;
        if to == TOP {
            check(
                root == "/" && has("subvolid=5"),
                "management root is not the top level",
            )?;
            top += 1;
        } else {
            check(
                root == "/@userdata" && has(&format!("subvolid={expected_id}")),
                "unexpected /data subvolume",
            )?;
            active += 1;
        }
    }
    check(top == 1 && active == 1, "require a unique pair of mounts")
}

pub(crate) fn verify() -> Result<Value> {
    let dir = runtime(false)?;
    let receipt = read(&dir)?;
    let lease = fs::File::open(TOP)?;
    lease
        .try_lock()
        .map_err(|_| bad("busy during verification"))?;
    let v = Volume::open(Fd::root(TOP)?, Some(Fd::root(LIVE)?), true)?;
    let item = v.data.info()?;
    mounts(&fs::read_to_string("/proc/self/mountinfo")?, item.id)?;
    check(
        receipt["active_id"] == item.id
            && receipt["active_uuid"] == hex(&item.uuid)
            && receipt["fsid"] == hex(&v.top.fsid()?)
            && v.data.stat()?.ino == 256,
        "live mount disagrees with the boot decision",
    )?;
    Ok(receipt)
}

pub(crate) fn command(args: &[&str]) -> Result<Option<Value>> {
    match args {
        ["prepare"] => prepare(|_| {}).map(Some),
        ["verify"] => verify().map(Some),
        ["--version"] => {
            println!("Canopy Startup 0.1.0");
            Ok(None)
        }
        ["--help"] | [] => {
            println!(
                "Canopy Startup 0.1.0 · experimental ROM storage hook\n  prepare  before mounting /data, after /mnt/canopy is ready\n  verify   immediately after mounting @userdata and before starting users\nRequires exclusive Btrfs top level, barriers and notreelog. Stop on any error.\nNo formatting, mounting, trial acceptance or Android policy changes."
            );
            Ok(None)
        }
        _ => Err(invalid("expected prepare or verify")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mount_shape_must_match() {
        let t = "10 1 0:3 / /mnt/canopy rw,nosuid - btrfs /dev/loop0 rw,notreelog,subvolid=5\n11 1 0:4 /@userdata /data rw,nosuid - btrfs /dev/loop0 rw,notreelog,subvolid=256\n";
        assert!(mounts(t, 256).is_ok());
        assert!(mounts(t, 257).is_err());
        for (from, to) in [
            ("@userdata", "@old"),
            ("rw,nosuid", "ro,nosuid"),
            ("notreelog", "nobarrier,notreelog"),
            ("notreelog", "treelog"),
            ("subvolid=5", "subvolid=256"),
            ("btrfs", "f2fs"),
            ("/data ", "/data/x "),
        ] {
            assert!(mounts(&t.replace(from, to), 256).is_err());
        }
        assert!(mounts(&t.repeat(2), 256).is_err());
    }
    #[test]
    fn a_retry_must_not_adopt_a_stale_selection() {
        let record = json!({"schema":1,"fsid":"lab","active_id":258,"active_uuid":"test","action":"try-once",
         "trial_active":true,"mount_by_name":"@userdata","formatted":false,"default_changed":false,
         "decision":{"phase":"testing"}});
        let mut current = record.clone();
        current["mount_options_allow_writes"] = json!(true);
        assert!(validate(&record).is_ok());
        assert!(agree(&record, &current, "lab").is_ok());
        assert!(agree(&record, &current, "other").is_err());
        for key in [
            "active_id",
            "active_uuid",
            "decision",
            "mount_by_name",
            "trial_active",
            "mount_options_allow_writes",
        ] {
            let mut changed = current.clone();
            changed[key] = Value::Null;
            assert!(agree(&record, &changed, "lab").is_err());
        }
    }
}
