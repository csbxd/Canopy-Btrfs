// SPDX-License-Identifier: GPL-2.0-only
//! At a chosen boundary the writer stops itself. Its supervisor kills it,
//! samples the backing pages TWICE *before* unmount, then discards the live
//! loop. Only the sampled pages enter the next boot.
use super::*;
use crate::{
    btrfs::DATA,
    live::manage,
    recovery::run_at,
    recovery_sample::*,
    startup,
    sys::Fd,
    volume::{Volume, hex, layout},
};
pub(super) const ROUNDS: &[&str] = &[
    "seed",
    "cut-dirty",
    "reopen",
    "recover",
    "confirm",
    "return",
    "final",
    "cut-before",
    "cut-rename",
    "cut-after",
    "cut-revert",
    "cut-reverted",
    "cut-mount",
    "cut-receipt",
    "cut-trial",
    "cut-accept",
    "cut-accepted",
];

pub(super) fn action(args: &[&str]) -> Result<Value> {
    if args != ["pre-mount"] {
        return run_at(TOP, "/data", args, |_| {});
    }
    let decision = startup::prepare(|_| {})?;
    // Emulate a short-lived Android mount helper starting again. A second
    // process must find the same selection without consuming another trial.
    let owner = std::process::id();
    // SAFETY: the fixture is single threaded. A timeout must also evict
    // this helper if its parent dies while the probe is in progress.
    let retry = unsafe { libc::fork() };
    if retry == 0 {
        let same = unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) } == 0
            && unsafe { libc::getppid() } == owner as i32
            && startup::prepare(|_| {}).is_ok_and(|v| v == decision);
        unsafe { libc::_exit(i32::from(!same)) }
    }
    call(retry)?;
    let mut status = 0;
    call(unsafe { libc::waitpid(retry, &mut status, 0) })?;
    ensure(
        libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0,
        "retry changed the selection",
    )?;
    ensure(startup::verify().is_err(), "verified before mounting")?;
    Ok(decision)
}
fn string<'a>(record: &'a Value, k: &str) -> Result<&'a str> {
    record[k].as_str().ok_or_else(|| bad("missing trial field"))
}
pub(super) fn mount_active(what: &Value, version: usize) -> Result<Fd> {
    mount(LOOP, "/data", "btrfs", "subvol=@userdata,notreelog")?;
    ensure(&startup::verify()? == what, "post-mount receipt mismatch")?;
    let data = Fd::root("/data")?;
    let actual = data.info()?;
    ensure(
        data.fsid()? == Fd::root(TOP)?.fsid()?
            && !actual.read_only
            && actual.name == DATA
            && hex(&actual.uuid) == what["active_uuid"]
            && actual.id == what["active_id"],
        "mounted a different root",
    )?;
    ensure(
        action(&["pre-mount"]).is_err(),
        "allowed offline exchange on live mount",
    )?;
    if version != 0 {
        verify(&data, version)?;
    }
    Ok(data)
}
fn arm() -> Result<Value> {
    let s = action(&["status"])?;
    action(&[
        "arm",
        string(&s, "active_uuid")?,
        string(&s["snapshots"][0], "uuid")?,
    ])
}
pub(super) fn healthy(v: &Volume) -> Result<Value> {
    let h = v.data.health()?;
    ensure(
        h["devices"] == 1
            && h["sectorSize"] == 4096
            && h["nodeSize"] == 16384
            && h["nestedSubvolumes"] == 0
            && h["deviceErrors"]
                == json!({"read":0,"write":0,"corruption":0,"generation":0,"flush":0}),
        "health or geometry mismatch",
    )?;
    Ok(h)
}
fn version_of(d: &Fd) -> Result<usize> {
    for version in 1..=3 {
        if verify(d, version).is_ok() {
            return Ok(version);
        }
    }
    Err(bad("no complete payload version"))
}
fn inspect() -> Result<Value> {
    let state = action(&["status"])?;
    let v = Volume::open(Fd::root(TOP)?, None, true)?;
    let (_, info) = check_snapshot(&v)?;
    let other = v.top.dir(string(&state, "alternate_name")?)?;
    ensure(
        state["decision"]["snapshot"] == hex(&info.uuid)
            && state["snapshots"][0]["label"] == "recovery-baseline",
        "baseline snapshot missing",
    )?;
    Ok(
        json!({"phase":state["decision"]["phase"],"fsid":state["decision"]["fsid"],
        "active_id":state["active_id"],"active_uuid":state["active_uuid"],
        "active_version":version_of(&v.data)?,"alternate_id":other.info()?.id,
        "alternate_version":version_of(&other)?,"snapshot_id":info.id,"snapshot_verified":true,
        "health":healthy(&v)?}),
    )
}

fn clean(round: &str, before: &Value) -> Result<Value> {
    let mut version = 2usize;
    let (selected, expected) = match round {
        "seed" => {
            let top = Fd::root(TOP)?;
            ensure(top.names(2)?.is_empty(), "expected an empty synthetic top")?;
            layout(&top)?;
            (action(&["pre-mount"])?, "no-trial")
        }
        "recover" => (action(&["pre-mount"])?, "auto-return"),
        "confirm" => {
            version = 3;
            (action(&["pre-mount"])?, "accepted")
        }
        "return" => {
            let s = action(&["status"])?;
            action(&["return", string(&s["decision"], "trial")?])?;
            (action(&["pre-mount"])?, "original")
        }
        "final" => (action(&["pre-mount"])?, "original"),
        _ => return Err(bad("unknown clean boot")),
    };
    ensure(selected["action"] == expected, "wrong selection")?;
    let d = mount_active(&selected, if round == "seed" { 0 } else { version })?;
    if round == "seed" {
        change_version(1)?;
        manage(&["snapshot", "recovery-baseline"])?;
        change_version(2)?;
    }
    verify(&d, version)?;
    let root = d.info()?;
    let actual = fs::read_to_string("/proc/self/mountinfo")?;
    ensure(
        actual
            .lines()
            .any(|l| l.contains(" /@userdata /data ") && l.contains(&format!(" - btrfs {LOOP} "))),
        "not a direct Btrfs /data",
    )?;
    drop(d);
    umount("/data")?;
    let recovered = inspect_after_mount(round, before)?;
    if matches!(round, "seed" | "recover") {
        arm()?;
    }
    let end = inspect()?;
    ensure(
        end["active_uuid"] == hex(&root.uuid),
        "selected root changed on unmount",
    )?;
    Fd::root(TOP)?.sync_fs()?;
    Ok(
        json!({"action":expected,"before":before,"recovered":recovered,"after":end,
        "mounted":"/data","subvolume":DATA,"verified_version":version,
        "active_id":root.id,"mount_guard":true,"fresh_process_retry":true,"verified_mount":true,"interrupted":false}),
    )
}
fn inspect_after_mount(round: &str, before: &Value) -> Result<Value> {
    if round == "seed" {
        return Ok(Value::Null);
    }
    let s = inspect()?;
    if round == "recover" {
        let (v, other) = if before["active_version"] == 2 {
            (&before["active_id"], &before["alternate_id"])
        } else {
            (&before["alternate_id"], &before["active_id"])
        };
        ensure(
            s["phase"] == "returned"
                && s["active_version"] == 2
                && &s["active_id"] == v
                && &s["alternate_id"] == other,
            "automatic return lost a root",
        )?;
    }
    Ok(s)
}

pub(super) fn stop(point: &str) -> ! {
    if fs::write("/event", point).is_ok() {
        // SAFETY: only this disposable child, never PID 1.
        unsafe {
            libc::raise(libc::SIGSTOP);
        }
    }
    unsafe { libc::_exit(91) }
}
fn fault(round: &str) -> Result<()> {
    let trigger = match round {
        "cut-dirty" => return ordinary::dirty(),
        "cut-before" => "before-exchange",
        "cut-rename" => "exchange-before-sync",
        "cut-after" => "after-exchange",
        "cut-revert" => "before-revert",
        "cut-reverted" => "after-revert",
        "cut-mount" => "before-trial-mount",
        "cut-receipt" => "before-boot-receipt",
        "cut-trial" | "cut-accept" | "cut-accepted" => {
            let candidate = action(&["pre-mount"])?;
            ensure(candidate["action"] == "try-once", "trial not armed")?;
            let dir = mount_active(&candidate, 1)?;
            change_version(3)?;
            verify(&dir, 3)?;
            if round == "cut-trial" {
                stop("trial-mounted");
            }
            drop(dir);
            umount("/data")?;
            let point = if round == "cut-accept" {
                "accept-before-publish"
            } else {
                "accepted"
            };
            run_at(
                TOP,
                "/data",
                &["accept", string(&candidate["decision"], "trial")?],
                |p| {
                    if p == point {
                        stop(p)
                    }
                },
            )?;
            return Err(bad("accept did not interrupt"));
        }
        _ => return Err(bad("invalid interruption")),
    };
    startup::prepare(|p| {
        if p == trigger {
            stop(p)
        }
    })?;
    Err(bad("unexpected trial phase"))
}

fn interrupt(round: &str) -> Result<String> {
    // SAFETY: no threads. This child inherits only the lab namespace and gets
    // a parent-death signal so the PID 1 timeout also covers stopped writers.
    let parent = std::process::id();
    let pid = unsafe { libc::fork() };
    if pid == 0 {
        if unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) } == 0
            && unsafe { libc::getppid() } == parent as i32
            && let Err(e) = fault(round)
        {
            let _ = fs::write("/reason", e.to_string());
        }
        unsafe { libc::_exit(90) }
    }
    call(pid)?;
    let mut status = 0;
    call(unsafe { libc::waitpid(pid, &mut status, libc::WUNTRACED) })?;
    if !libc::WIFSTOPPED(status) {
        return Err(Error::other(
            fs::read_to_string("/reason").unwrap_or_else(|_| "writer exited early".to_string()),
        ));
    }
    let sig = libc::WSTOPSIG(status);
    call(unsafe { libc::kill(pid, libc::SIGKILL) })?;
    call(unsafe { libc::waitpid(pid, &mut status, 0) })?;
    ensure(
        sig == libc::SIGSTOP
            && libc::WIFSIGNALED(status)
            && libc::WTERMSIG(status) == libc::SIGKILL,
        "missed process interruption",
    )?;
    fs::read_to_string("/event")
}

pub(super) fn exercise(round: &str, file: &File) -> Result<(Value, Option<Vec<u8>>)> {
    if round == "reopen" {
        return Ok((ordinary::reopen()?, None));
    }
    let before = if matches!(round, "seed" | "cut-dirty") {
        Value::Null
    } else {
        inspect().ctx("input")?
    };
    if !round.starts_with("cut-") {
        return Ok((clean(round, &before)?, None));
    }
    let point = interrupt(round)?;
    // No filesystem flush, syncfs or unmount between the hook and both reads.
    let saved = sparse::pack(file)?;
    ensure(sparse::pack(file)? == saved, "backing pages still changing")?;
    let incomplete = matches!(
        round,
        "cut-before"
            | "cut-rename"
            | "cut-after"
            | "cut-mount"
            | "cut-receipt"
            | "cut-revert"
            | "cut-reverted"
    );
    if incomplete {
        ensure(
            startup::prepare(|_| {}).is_err(),
            "same-boot retry after incomplete decision was allowed",
        )?;
    }
    let mounted = !empty_data(&fs::read_to_string("/proc/self/mountinfo")?);
    ensure(
        mounted == matches!(round, "cut-trial" | "cut-dirty"),
        "unexpected /data visibility",
    )?;
    let live = if round == "cut-dirty" {
        ordinary::observed()?
    } else {
        Value::Null
    };
    if mounted {
        umount("/data")?;
    }
    Ok((
        json!({"before":before,"event":point,"interrupted":true,"signal":libc::SIGKILL,
        "incomplete_retry_refused":incomplete,"ordinary":live,"data_mounted_at_cut":mounted,"sampled_before_unmount":true,"identical_reads":2}),
        Some(saved),
    ))
}
