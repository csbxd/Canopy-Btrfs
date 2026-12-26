// SPDX-License-Identifier: GPL-2.0-only
//! Multi-boot storage lab. Compiled only into the test initramfs. One fresh
//! virtio test disk, no Android services or phone partition operations.
use crate::{
    btrfs::*,
    lab::{mount, umount},
    live::manage,
    sys::*,
    volume::*,
};
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Result, Write},
    path::Path,
};

#[path = "receive_test.rs"]
mod receive_test;

const DISK: &str = "/dev/vda";
const TOP_DIR: &str = "/mnt/canopy";
const SPARE: &str = "@trial";
const JOURNAL: &str = "canopy-state";
const NEXT: &str = "canopy-state.new";
const POLICY: [&str; 3] = ["zstd", "lzo", "zlib"];
const ROLES: [&str; 3] = ["system", "media", "user"];

fn ensure(valid: bool, msg: &'static str) -> Result<()> {
    if valid { Ok(()) } else { Err(bad(msg)) }
}

fn validate_environment() -> Result<String> {
    ensure(
        std::process::id() == 1
            && Path::new("/lab/continuity").is_file()
            && Path::new("/canopy-guest").is_file(),
        "requires the storage initramfs",
    )?;
    let cmd = fs::read_to_string("/proc/cmdline")?;
    let mut stages = cmd
        .split_whitespace()
        .filter_map(|s| s.strip_prefix("canopy_boot="));
    let stage = stages.next().ok_or_else(|| invalid("missing test stage"))?;
    ensure(
        stages.next().is_none()
            && matches!(
                stage,
                "receive"
                    | "first"
                    | "update"
                    | "before"
                    | "after"
                    | "undo"
                    | "arm"
                    | "trial"
                    | "fallback"
                    | "rearm"
                    | "commit"
                    | "verify"
            ),
        "unknown stage",
    )?;
    for _ in 0..50 {
        if Path::new("/sys/class/block/vda/serial").is_file() && Path::new(DISK).exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
    ensure(
        fs::read_to_string("/sys/class/block/vda/serial")?.trim() == "CANOPY-LAB-DISK"
            && fs::read_to_string("/sys/class/block/vda/size")?.trim() == "1048576"
            && !Path::new("/dev/vdb").exists(),
        "unexpected virtio lab disk",
    )?;
    Ok(stage.to_owned())
}

fn store(dir: &Fd, name: &str, bytes: &[u8]) -> Result<()> {
    let mut file = dir.create(name)?;
    file.write_all(bytes)?;
    file.sync_file()
}
fn bytes(version: usize) -> Vec<u8> {
    format!("Canopy userdata trial #{version:02}\n")
        .as_bytes()
        .repeat(32768)
}

fn change_version(version: usize) -> Result<()> {
    manage(&["policy", POLICY[version - 1]])?;
    let data = Fd::root("/data")?;
    for role in ROLES {
        try_existing(data.mkdir(role))?;
        let dir = data.dir(role)?;
        store(&dir, "new", format!("{role}/{version}").as_bytes())?;
        dir.rename("new", "state", 0)?;
    }
    store(&data, "new", &bytes(version))?;
    data.rename("new", "payload", 0)?;
    data.sync_fs()
}

fn verify(dir: &Fd, version: usize) -> Result<u64> {
    let how = POLICY[version - 1];
    ensure(
        dir.read_property()?.as_deref() == Some(how),
        "wrong directory compression policy",
    )?;
    for role in ROLES {
        let mut saved = Vec::new();
        dir.dir(role)?
            .reader("state")?
            .take(128)
            .read_to_end(&mut saved)?;
        ensure(
            saved == format!("{role}/{version}").as_bytes(),
            "wrong directory version",
        )?;
    }
    let mut file = dir.reader("payload")?;
    let info = file.measure()?;
    let expected = bytes(version);
    ensure(
        info.logical == expected.len() as u64
            && info.encoded == info.logical
            && info.methods == [8, 4, 2][version - 1]
            && info.stored < info.logical,
        "wrong extent encoding",
    )?;
    let mut data = Vec::new();
    file.read_to_end(&mut data)?;
    ensure(data == expected, "payload differs")?;
    Ok(info.stored)
}

fn mount_active(top: &Fd) -> Result<Fd> {
    ensure(!Path::new("/data/payload").exists(), "already mounted")?;
    mount(DISK, "/data", "btrfs", "subvol=@userdata")?;
    let data = Fd::root("/data")?;
    ensure(
        data.info()?.uuid == top.dir(DATA)?.info()?.uuid && data.fsid()? == top.fsid()?,
        "unexpected active subvolume",
    )?;
    Ok(data)
}

fn offline() -> Result<()> {
    ensure(
        !fs::read_to_string("/proc/self/mounts")?
            .lines()
            .any(|line| line.split_whitespace().nth(1) == Some("/data")),
        "must unmount the data root before switching",
    )
}

fn swap(top: &Fd) -> Result<()> {
    offline()?;
    top.rename(DATA, SPARE, 2)?;
    top.sync_fs()
}

fn save_state(top: &Fd, state: &mut Value, phase: &str) -> Result<()> {
    state["phase"] = json!(phase);
    store(top, NEXT, &serde_json::to_vec(state)?)?;
    top.rename(NEXT, JOURNAL, 0)?;
    top.sync_fs()
}

fn read_state(top: &Fd) -> Result<Value> {
    let mut record = Vec::new();
    top.reader(JOURNAL)?.take(4097).read_to_end(&mut record)?;
    ensure(record.len() <= 4096, "oversized journal")?;
    let state: Value = serde_json::from_slice(&record)?;
    ensure(
        state["format"] == 1 && state["fsid"] == hex(&top.fsid()?),
        "journal disk mismatch",
    )?;
    Ok(state)
}

// Select by identity. A pending exchange may or may not have reached disk.
// Without explicit acceptance the original wins on the next boot, except
// for one armed attempt. Never act on an unknown or duplicated identity.
fn selection(phase: &str, active: &str, other: &str, original: &str, trial: &str) -> Result<bool> {
    ensure(
        !original.is_empty()
            && !trial.is_empty()
            && original != trial
            && ((active == original && other == trial) || (active == trial && other == original)),
        "unrecognized root pair",
    )?;
    let wanted = match phase {
        "pending" | "testing" | "original" => original,
        "armed" | "accepted" => trial,
        _ => return Err(bad("unrecognized journal phase")),
    };
    Ok(active != wanted)
}

fn check_snapshot(v: &Volume) -> Result<(String, Info)> {
    let entries = v.status(ACTIVE)?;
    let history = entries["snapshots"]
        .as_array()
        .ok_or_else(|| bad("no snapshots"))?;
    ensure(
        history.len() == 1 && history[0]["kept"] == true,
        "lost keep marker",
    )?;
    let name = history[0]["name"].as_str().ok_or_else(|| bad("no label"))?;
    let (snapshot, info) = v.snapshot(name)?;
    verify(&snapshot, 1)?;
    ensure(
        snapshot
            .create("immutable")
            .err()
            .and_then(|e| e.raw_os_error())
            == Some(libc::EROFS),
        "snapshot is writable",
    )?;
    Ok((name.to_owned(), info))
}

pub fn run() -> Result<Value> {
    let stage = validate_environment()?;
    fs::create_dir_all(TOP_DIR)?;
    fs::create_dir("/data")?;
    mount(DISK, TOP_DIR, "btrfs", "subvolid=5")?;
    let top = Fd::root(TOP_DIR)?;
    if stage == "receive" {
        return receive_test::check(top);
    }
    let mut journal;
    let mut rolled_back = false;
    let mut changed = false;
    let mut version = None;
    let mut references = None;
    let mut phase_at_boot = "empty".to_string();
    if stage == "first" {
        ensure(
            top.names(2)?.is_empty(),
            "the first boot requires an empty test disk",
        )?;
        layout(&top)?;
        let active = mount_active(&top)?;
        change_version(1)?;
        let state =
            manage(&["snapshot", "boot-baseline"])?.ok_or_else(|| bad("no snapshot state"))?;
        let entry = &state["snapshots"][0];
        let name = entry["name"].as_str().ok_or_else(|| bad("no name"))?;
        let expect = entry["uuid"]
            .as_str()
            .ok_or_else(|| bad("no snapshot UUID"))?;
        manage(&["keep", name, expect, "on"])?;
        ensure(
            manage(&["drop", name, expect]).is_err(),
            "kept snapshot was deleted",
        )?;
        references = Some(verify(&active, 1)?);
        version = Some(1);
        journal = json!({"format":1,"phase":"created","original":hex(&active.info()?.uuid),
            "fsid":hex(&top.fsid()?),"snapshot":expect});
        drop(active);
        umount("/data")?;
        save_state(&top, &mut journal, "created")?;
    } else {
        journal = read_state(&top)?;
        let phase = journal["phase"]
            .as_str()
            .ok_or_else(|| bad("missing phase"))?;
        phase_at_boot = phase.to_owned();
        let original = journal["original"]
            .as_str()
            .ok_or_else(|| bad("missing original"))?;
        if stage == "update" {
            ensure(
                phase == "created" && original == hex(&top.dir(DATA)?.info()?.uuid),
                "wrong starting root",
            )?;
            let active = mount_active(&top)?;
            verify(&active, 1)?;
            change_version(2)?;
            references = Some(verify(&active, 2)?);
            version = Some(2);
            drop(active);
            umount("/data")?;
            let v = Volume::open(Fd::root(TOP_DIR)?, None, true)?;
            let (name, saved) = check_snapshot(&v)?;
            ensure(
                saved.origin == v.data.info()?.uuid && journal["snapshot"] == hex(&saved.uuid),
                "wrong snapshot source",
            )?;
            let spare = top.make_subvolume(SPARE, Some(&v.snapshot(&name)?.0), false)?;
            journal["trial"] = json!(hex(&spare.uuid));
            save_state(&top, &mut journal, "original")?;
        } else {
            let trial = journal["trial"]
                .as_str()
                .ok_or_else(|| bad("missing trial"))?;
            let a = top.dir(DATA)?.info()?;
            let b = top.dir(SPARE)?.info()?;
            let candidate = if hex(&a.uuid) == trial { &a } else { &b };
            ensure(
                !a.read_only
                    && !b.read_only
                    && a.parent == TOP
                    && b.parent == TOP
                    && hex(&candidate.origin) == journal["snapshot"],
                "invalid trial roots",
            )?;
            if selection(phase, &hex(&a.uuid), &hex(&b.uuid), original, trial)? {
                swap(&top)?;
                rolled_back = true;
            }
            match stage.as_str() {
                "before" | "after" | "arm" | "rearm" => {
                    let wanted = if stage == "after" {
                        "pending"
                    } else {
                        "original"
                    };
                    ensure(phase == wanted, "unexpected preparation state")?;
                    verify(&top.dir(DATA)?, 2)?;
                    verify(&top.dir(SPARE)?, if stage == "rearm" { 3 } else { 1 })?;
                    save_state(&top, &mut journal, "pending")?;
                    if stage != "before" {
                        swap(&top)?;
                        changed = true;
                        if stage != "after" {
                            save_state(&top, &mut journal, "armed")?;
                        }
                    }
                }
                "undo" | "fallback" => {
                    ensure(
                        rolled_back
                            && phase
                                == if stage == "undo" {
                                    "pending"
                                } else {
                                    "testing"
                                },
                        "expected automatic rollback",
                    )?;
                    let active = mount_active(&top)?;
                    references = Some(verify(&active, 2)?);
                    version = Some(2);
                    verify(&top.dir(SPARE)?, if stage == "undo" { 1 } else { 3 })?;
                    drop(active);
                    umount("/data")?;
                    save_state(&top, &mut journal, "original")?;
                }
                "trial" | "commit" => {
                    ensure(phase == "armed" && !rolled_back, "trial not armed")?;
                    save_state(&top, &mut journal, "testing")?;
                    let active = mount_active(&top)?;
                    if stage == "trial" {
                        verify(&active, 1)?;
                        change_version(3)?;
                    }
                    references = Some(verify(&active, 3)?);
                    version = Some(3);
                    verify(&top.dir(SPARE)?, 2)?;
                    if stage == "commit" {
                        save_state(&top, &mut journal, "accepted")?;
                    }
                    drop(active);
                }
                "verify" => {
                    ensure(
                        phase == "accepted" && !rolled_back,
                        "acceptance was not durable",
                    )?;
                    let active = mount_active(&top)?;
                    references = Some(verify(&active, 3)?);
                    verify(&top.dir(SPARE)?, 2)?;
                    version = Some(3);
                    drop(active);
                    umount("/data")?;
                }
                _ => return Err(invalid("unexpected test stage")),
            }
        }
    }
    let manager = Volume::open(Fd::root(TOP_DIR)?, None, true)?;
    let (_, info) = check_snapshot(&manager)?;
    ensure(
        journal["snapshot"] == hex(&info.uuid) && journal["original"] == hex(&info.origin),
        "snapshot identity mismatch",
    )?;
    let active = manager.data.info()?;
    let (node, sector) = manager.data.geometry()?;
    let stop = matches!(stage.as_str(), "before" | "after" | "trial" | "commit");
    let record = json!({"step":stage,"kernel":fs::read_to_string("/proc/sys/kernel/osrelease")?.trim(),
        "active_id":active.id,"snapshot_id":info.id,"snapshot_kept":true,"snapshot_readonly":true,
        "at_boot":phase_at_boot,"phase":journal["phase"],"automatic_rollback":rolled_back,
        "prepared_exchange":changed,"verified_version":version,"referenced_bytes":references,
        "sector":sector,"node":node,"interrupt_requested":stop,"verified_snapshot_version":1});
    drop(manager);
    top.sync_fs()?;
    drop(top);
    if stop {
        println!("CANOPY_CUT {record}");
        std::io::stdout().flush()?;
        loop {
            std::thread::park();
        }
    }
    offline()?;
    umount(TOP_DIR)?;
    Ok(record)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_implicit_commit_after_a_stop() {
        for phase in ["original", "pending", "testing"] {
            assert!(!selection(phase, "a", "b", "a", "b").unwrap());
            assert!(selection(phase, "b", "a", "a", "b").unwrap());
        }
        for phase in ["armed", "accepted"] {
            assert!(selection(phase, "a", "b", "a", "b").unwrap());
            assert!(!selection(phase, "b", "a", "a", "b").unwrap());
        }
        for p in [
            ("pending", "a", "c", "a", "b"),
            ("testing", "a", "a", "a", "a"),
            ("bad", "a", "b", "a", "b"),
        ] {
            assert!(selection(p.0, p.1, p.2, p.3, p.4).is_err());
        }
    }
}
