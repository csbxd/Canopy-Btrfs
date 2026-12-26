// SPDX-License-Identifier: GPL-2.0-only
//! Drive the production offline state machine from the disposable guest.
use super::*;
use crate::recovery::run_at;

fn action(args: &[&str]) -> Result<Value> {
    run_at(TOP_DIR, "/data", args, |_| {})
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
    let record = json!({"step":name,"at_boot":at_boot,"fault":point,"phase":phase,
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
    let data = mount_active(top)?;
    verify(&data, version)?;
    ensure(
        action(&["pre-mount"]).is_err(),
        "a live data mount was accepted",
    )?;
    drop(data);
    umount("/data")
}
fn run_trial(top: &Fd) -> Result<()> {
    let data = mount_active(top)?;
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
pub fn run(top: Fd, name: &str) -> Result<Value> {
    let at_boot;
    let mut rollback = false;
    let mut version = 2u64;
    let mut restored_from = None;
    if name == "guard-setup" {
        ensure(top.names(2)?.is_empty(), "nonempty lab disk")?;
        layout(&top)?;
        ensure(
            action(&["pre-mount"])?["action"] == "no-trial",
            "unsolicited trial",
        )?;
        let active = mount_active(&top)?;
        change_version(1)?;
        manage(&["snapshot", "recovery-baseline"])?;
        change_version(2)?;
        verify(&active, 2)?;
        drop(active);
        umount("/data")?;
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
            "guard-before" | "guard-rename" | "guard-after" | "guard-before-back"
            | "guard-after-back" | "guard-mount" => {
                let (trigger, phase) = match name {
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
                    action(&["pre-mount"])?["action"] == "original",
                    "duplicate exchange",
                )?;
                check_root(&top, 2)?;
                check_quarantine(&r, &top, if name == "guard-recover5" { 3 } else { 1 })?;
                arm()?;
            }
            "guard-trial" | "guard-commit" => {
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
                run_at(TOP_DIR, "/data", &["accept", trial], |point| {
                    if point == "accepted" {
                        cut(name, &at_boot, point, "accepted")
                    }
                })?;
                return Err(bad("acceptance interruption point not reached"));
            }
            "guard-confirm" => {
                let r = action(&["pre-mount"])?;
                ensure(
                    r["action"] == "accepted" && r["active_uuid"] == trial,
                    "commit did not survive",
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
    let report = json!({"step":name,"at_boot":at_boot,"phase":state["decision"]["phase"],
        "active_id":state["active_id"],"automatic_rollback":rollback,"root_before_recovery":restored_from,
        "verified_version":version,"verified_snapshot_version":1,"snapshot_id":info.id,
        "snapshot_kept":true,"snapshot_readonly":true,"interrupt_requested":false,
        "retained_roots":count,"live_mount_refused":name!="guard-setup",
        "kernel":fs::read_to_string("/proc/sys/kernel/osrelease")?.trim()});
    drop(v);
    top.sync_fs()?;
    drop(top);
    umount(TOP_DIR)?;
    Ok(report)
}
