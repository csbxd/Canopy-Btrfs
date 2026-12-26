// SPDX-License-Identifier: GPL-2.0-only
//! Drive the experimental offline state machine from the disposable guest.
use super::*;
use crate::recovery::run_at;

const STARTUP: &str = "/canopy-startup";
fn coordinated() -> bool {
    Path::new(STARTUP).is_file()
}
fn external(bin: &str, args: &[&str]) -> Result<Value> {
    let out = std::process::Command::new(bin).args(args).output()?;
    if !out.status.success() {
        return Err(std::io::Error::other(
            String::from_utf8_lossy(&out.stderr).into_owned(),
        ));
    }
    Ok(serde_json::from_slice(&out.stdout)?)
}
fn action(args: &[&str]) -> Result<Value> {
    if coordinated() && args == ["pre-mount"] {
        let original = external(STARTUP, &["prepare"])?;
        ensure(
            original == external(STARTUP, &["prepare"])?,
            "a second init action changed the boot selection",
        )?;
        ensure(
            external(STARTUP, &["verify"]).is_err(),
            "early verification succeeded with no data root",
        )?;
        return Ok(original);
    }
    if Path::new("/canopy-recover").is_file() {
        return external("/canopy-recover", args);
    }
    run_at(TOP_DIR, "/data", args, |_| {})
}

fn mount_checked(top: &Fd) -> Result<Fd> {
    if !coordinated() {
        return mount_active(top);
    }
    let selected = action(&["pre-mount"])?;
    // Prove a successful Btrfs mount of the wrong root is still refused.
    mount(DISK, "/data", "btrfs", "subvolid=5,notreelog")?;
    ensure(
        external(STARTUP, &["verify"]).is_err(),
        "incorrect top-level data mount accepted",
    )?;
    umount("/data")?;
    let data = mount_active(top)?;
    ensure(
        external(STARTUP, &["verify"])? == selected
            && selected["active_uuid"] == hex(&data.info()?.uuid),
        "startup verification differed from the cached selection",
    )?;
    ensure(
        external(STARTUP, &["prepare"]).is_err(),
        "changed a live selection",
    )?;
    // Only a successful fresh-process retry and post-mount check reach this point.
    fs::write("/lab/verified", b"1")?;
    Ok(data)
}
fn observed() -> bool {
    Path::new("/lab/verified").is_file()
}
fn arm() -> Result<Value> {
    let s = action(&["status"])?;
    let id = s["active_uuid"]
        .as_str()
        .ok_or_else(|| bad("missing source"))?;
    let checkpoint = s["snapshots"][0]["uuid"]
        .as_str()
        .ok_or_else(|| bad("missing snapshot"))?;
    ensure(
        action(&["arm", checkpoint, id]).is_err(),
        "accepted swapped identifiers",
    )?;
    let armed = action(&["arm", id, checkpoint])?;
    ensure(
        action(&["arm", id, checkpoint]).is_err(),
        "overlapping trial",
    )?;
    Ok(armed)
}
fn cut(name: &str, at_boot: &str, point: &str, phase: &str) -> ! {
    let record = json!({"step":name,"external_controller":Path::new("/canopy-recover").is_file(),"startup_verified":observed(),"at_boot":at_boot,"fault":point,"phase":phase,
        "kernel":fs::read_to_string("/proc/sys/kernel/osrelease").unwrap().trim(),
        "interrupt_requested":true});
    // Do not call sync here. One failure point is between a rename and syncfs.
    println!("CANOPY_CUT {record}");
    std::io::stdout().flush().unwrap();
    loop {
        std::thread::park();
    }
}
fn check_root(top: &Fd, version: usize) -> Result<()> {
    let data = mount_checked(top)?;
    verify(&data, version)?;
    ensure(
        action(&["pre-mount"]).is_err(),
        "a live data mount was accepted",
    )?;
    drop(data);
    umount("/data")
}
fn run_trial(top: &Fd) -> Result<()> {
    let data = mount_checked(top)?;
    verify(&data, 1)?;
    change_version(3)?;
    verify(&data, 3)?;
    drop(data);
    Ok(())
}
fn check_quarantine(v: &Value, top: &Fd, version: usize) -> Result<()> {
    let name = v["alternate_name"].as_str().ok_or_else(|| bad("reserve"))?;
    verify(&top.dir(name)?, version)?;
    Ok(())
}

// Corrupt only the synthetic test journal, never the underlying Btrfs tree.
// Check that the controller refuses every malformed input before touching
// either root, then put the original, valid decision back.
fn invalid_records(top: &Fd, missing: bool) -> Result<()> {
    let dir = top.dir(".canopy-recovery")?;
    let mut bytes = Vec::new();
    dir.reader("decision")?.read_to_end(&mut bytes)?;
    let valid: Value = serde_json::from_slice(&bytes)?;
    let mut wrong_root = valid.clone();
    wrong_root["trial"] = json!("a".repeat(32));
    let mut other_fs = valid.clone();
    other_fs["fsid"] = json!("b".repeat(32));
    let mut unknown = valid;
    unknown["phase"] = json!("unrecognized");
    let current = top.dir(DATA)?.info()?.uuid;
    dir.rename("decision", "fixture-original", 1)?;
    if missing {
        ensure(
            action(&["pre-mount"]).is_err(),
            "lost decision implicitly accepted the trial",
        )?;
    }
    for data in [
        b"{".to_vec(),
        serde_json::to_vec(&unknown)?,
        serde_json::to_vec(&other_fs)?,
        serde_json::to_vec(&wrong_root)?,
        vec![0; 4096],
    ] {
        store(&dir, "decision", &data)?;
        ensure(
            action(&["pre-mount"]).is_err(),
            "damaged receipt was accepted",
        )?;
        ensure(
            current == top.dir(DATA)?.info()?.uuid,
            "failure changed the selected root",
        )?;
        dir.unlink("decision")?;
    }
    dir.rename("fixture-original", "decision", 1)?;
    dir.sync_fs()
}
fn unexpected_arm(why: &str) -> Result<()> {
    let state = action(&["status"])?;
    let id = state["active_uuid"]
        .as_str()
        .ok_or_else(|| bad("active UUID"))?;
    let snapshot = state["snapshots"][0]["uuid"]
        .as_str()
        .ok_or_else(|| bad("source snapshot"))?;
    let result = action(&["arm", id, snapshot]);
    ensure(
        result.is_err_and(|e| e.to_string().contains(why)),
        "did not reject trial for expected reason",
    )
}
fn negative_checks(top: &Fd) -> Result<Value> {
    let initial = action(&["status"])?;
    let selected = initial["active_uuid"].clone();
    let count = top.names(40)?.len();
    invalid_records(top, false)?;
    fs::create_dir("/mnt/duplicate")?;
    mount(DISK, "/mnt/duplicate", "btrfs", "subvolid=5,notreelog")?;
    ensure(action(&["pre-mount"]).is_err(), "second view was accepted")?;
    umount("/mnt/duplicate")?;
    let data = top.dir(DATA)?;
    let child = data.make_subvolume("nested", None, false)?;
    unexpected_arm("nested subvolumes")?;
    data.destroy_checked("nested", &child, true)?;
    let pressure = top.create("fixture-reserved")?;
    // Reserve in the test image without allocating a large userspace buffer.
    for step in 0..128 {
        if data.space()?.available <= 24 << 20 {
            break;
        }
        let size = 4i64 << 20;
        let rc = unsafe { libc::fallocate(pressure.number(), 0, step * size, size) };
        if rc < 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    let available = data.space()?.available;
    ensure(available <= 24 << 20, "pressure test missed threshold")?;
    unexpected_arm("insufficient space")?;
    drop(pressure);
    top.unlink("fixture-reserved")?;
    top.sync_fs()?;
    let after = action(&["status"])?;
    ensure(
        after["active_uuid"] == selected
            && initial["decision"] == after["decision"]
            && count == top.names(40)?.len(),
        "refused operations changed state",
    )?;
    Ok(
        json!({"malformed_records_refused":5,"alias_refused":true,"nested_refused":true,
        "space_available_at_refusal":available,"low_space_refused":true,"roots_unchanged":true}),
    )
}

fn interrupt_arm(name: &str, phase: &str, fault: &str) -> Result<()> {
    let state = action(&["status"])?;
    let current = state["active_uuid"]
        .as_str()
        .ok_or_else(|| bad("active UUID"))?;
    let snapshot = state["snapshots"][0]["uuid"]
        .as_str()
        .ok_or_else(|| bad("source snapshot"))?;
    run_at(TOP_DIR, "/data", &["arm", current, snapshot], |point| {
        if point == fault {
            cut(name, phase, point, phase);
        }
    })?;
    Err(bad("missed arm failure"))
}
pub fn run(top: Fd, name: &str) -> Result<Value> {
    let at_boot;
    let mut rollback = false;
    let mut version = 2u64;
    let mut restored_from = None;
    let mut rejection = Value::Null;
    if matches!(name, "guard-setup" | "guard-arm-cut") {
        ensure(top.names(2)?.is_empty(), "nonempty lab disk")?;
        layout(&top)?;
        ensure(
            action(&["pre-mount"])?["action"] == "no-trial",
            "unsolicited trial",
        )?;
        let active = mount_checked(&top)?;
        change_version(1)?;
        manage(&["snapshot", "recovery-baseline"])?;
        change_version(2)?;
        verify(&active, 2)?;
        drop(active);
        umount("/data")?;
        if name == "guard-arm-cut" {
            interrupt_arm(name, "empty", "arm-before-publish")?;
        }
        arm()?;
        at_boot = "empty".to_string();
    } else if name == "guard-retry-arm" {
        ensure(
            action(&["pre-mount"])?["action"] == "no-trial",
            "accepted interrupted staging",
        )?;
        check_root(&top, 2)?;
        arm()?;
        at_boot = "empty".to_string();
    } else {
        let s = action(&["status"])?;
        at_boot = s["decision"]["phase"]
            .as_str()
            .ok_or_else(|| bad("no phase"))?
            .to_string();
        let trial = s["decision"]["trial"]
            .as_str()
            .ok_or_else(|| bad("no trial id"))?;
        let origin = s["decision"]["original"]
            .as_str()
            .ok_or_else(|| bad("no original id"))?;
        ensure(
            action(&["accept", origin]).is_err() && action(&["return", origin]).is_err(),
            "accepted a stale confirmation",
        )?;
        match name {
            "guard-intent-cut" | "guard-before" | "guard-rename" | "guard-after"
            | "guard-before-back" | "guard-after-back" | "guard-mount" => {
                let (trigger, phase) = match name {
                    "guard-intent-cut" => ("intent-before-publish", "armed"),
                    "guard-before" => ("before-exchange", "switching"),
                    "guard-rename" => ("exchange-before-sync", "switching"),
                    "guard-after" => ("after-exchange", "switching"),
                    "guard-before-back" => ("before-revert", "reverting"),
                    "guard-after-back" => ("after-revert", "reverting"),
                    _ => ("before-trial-mount", "testing"),
                };
                run_at(TOP_DIR, "/data", &["pre-mount"], |point| {
                    if point == trigger {
                        cut(name, &at_boot, point, phase)
                    }
                })?;
                return Err(bad("interruption point not reached"));
            }
            "guard-recover1" | "guard-recover2" | "guard-recover3" | "guard-recover4"
            | "guard-recover5" => {
                restored_from = Some(s["active_id"].clone());
                let r = action(&["pre-mount"])?;
                ensure(
                    r["action"] == "auto-return" && r["active_id"] == 256,
                    "failed to recover source",
                )?;
                rollback = true;
                ensure(
                    action(&["pre-mount"])?["action"]
                        == if coordinated() {
                            "auto-return"
                        } else {
                            "original"
                        },
                    "duplicate exchange",
                )?;
                check_root(&top, 2)?;
                check_quarantine(&r, &top, if name == "guard-recover5" { 3 } else { 1 })?;
                arm()?;
            }
            "guard-trial" | "guard-commit" | "guard-accept-cut" => {
                let r = action(&["pre-mount"])?;
                ensure(
                    r["action"] == "try-once" && r["active_uuid"] == trial,
                    "trial not selected",
                )?;
                run_trial(&top)?;
                if name == "guard-trial" {
                    cut(name, &at_boot, "trial-active", "testing");
                }
                umount("/data")?;
                if name == "guard-accept-cut" {
                    invalid_records(&top, true)?;
                }
                run_at(TOP_DIR, "/data", &["accept", trial], |point| {
                    if name == "guard-accept-cut" && point == "accept-before-publish" {
                        cut(name, &at_boot, point, "testing");
                    }
                    if point == "accepted" {
                        cut(name, &at_boot, point, "accepted")
                    }
                })?;
                return Err(bad("acceptance interruption point not reached"));
            }
            "guard-recover-unpublished" => {
                let r = action(&["pre-mount"])?;
                ensure(
                    r["action"] == "auto-return",
                    "unpublished acceptance was used",
                )?;
                rollback = true;
                restored_from = Some(s["active_id"].clone());
                check_root(&top, 2)?;
                check_quarantine(&r, &top, 3)?;
            }
            "guard-retire-cut" => {
                interrupt_arm(name, &at_boot, "prior-archived")?;
            }
            "guard-refuse" => {
                rejection = negative_checks(&top)?;
                check_root(&top, 2)?;
                check_quarantine(&s, &top, 3)?;
            }
            "guard-ro" => {
                // Set only this test mount read-only.
                let flags = libc::MS_BIND
                    | libc::MS_REMOUNT
                    | libc::MS_RDONLY
                    | libc::MS_NOSUID
                    | libc::MS_NODEV
                    | libc::MS_NOEXEC
                    | libc::MS_NOATIME;
                if unsafe {
                    libc::mount(
                        std::ptr::null(),
                        c"/mnt/canopy".as_ptr(),
                        std::ptr::null(),
                        flags as _,
                        std::ptr::null(),
                    )
                } != 0
                {
                    return Err(std::io::Error::last_os_error());
                }
                let inspect = action(&["status"])?;
                ensure(
                    inspect["mount_options_allow_writes"] == false
                        && action(&["pre-mount"]).is_err(),
                    "read-only guard failed",
                )?;
                verify(&top.dir(DATA)?, 2)?;
                rejection = json!({"read_only_status":true,"read_only_switch_refused":true});
                version = 0;
            }
            "guard-confirm" => {
                let r = action(&["pre-mount"])?;
                ensure(
                    r["action"] == "accepted" && r["active_uuid"] == trial,
                    "commit did not survive",
                )?;
                ensure(
                    action(&["accept", trial])?["active_uuid"] == trial,
                    "acceptance not idempotent",
                )?;
                check_root(&top, 3)?;
                check_quarantine(&r, &top, 2)?;
                version = 3;
            }
            "guard-return" => {
                let r = action(&["return", trial])?;
                ensure(r["active_uuid"] == origin, "explicit return did not work")?;
                ensure(
                    action(&["return", trial])?["active_uuid"] == origin,
                    "return repeated an exchange",
                )?;
                check_root(&top, 2)?;
                check_quarantine(&r, &top, 3)?;
            }
            "guard-final" => {
                let r = action(&["pre-mount"])?;
                ensure(
                    r["active_uuid"] == origin && r["action"] == "original",
                    "final state",
                )?;
                check_root(&top, 2)?;
                check_quarantine(&r, &top, 3)?;
            }
            _ => return Err(bad("unknown recovery stage")),
        }
    }
    let state = action(&["status"])?;
    let v = Volume::open(Fd::root(TOP_DIR)?, None, true)?;
    let (_, info) = check_snapshot(&v)?;
    ensure(info.id == 257, "unexpected checkpoint ID")?;
    let count = top
        .names(64)?
        .iter()
        .filter(|s| s.starts_with("@canopy-reserve-"))
        .count();
    let mut report = json!({"step":name,"external_controller":Path::new("/canopy-recover").is_file(),"startup_verified":observed(),"at_boot":at_boot,"phase":state["decision"]["phase"],
        "active_id":state["active_id"],"automatic_rollback":rollback,"root_before_recovery":restored_from,
        "verified_version":version,"verified_snapshot_version":1,"snapshot_id":info.id,
        "snapshot_kept":true,"snapshot_readonly":true,"interrupt_requested":false,
        "retained_roots":count,"live_mount_refused":name!="guard-setup",
        "kernel":fs::read_to_string("/proc/sys/kernel/osrelease")?.trim()});
    if !rejection.is_null() {
        report["negative_cases"] = rejection;
    }
    if name == "guard-ro" {
        report["live_mount_refused"] = Value::Null;
        report["verified_version"] = Value::Null;
    }
    drop(v);
    top.sync_fs()?;
    drop(top);
    umount(TOP_DIR)?;
    Ok(report)
}
