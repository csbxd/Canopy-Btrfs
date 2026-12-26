// SPDX-License-Identifier: GPL-2.0-only
//! Offline selection for a pre-provisioned Btrfs top level. No mounting, mkfs,
//! default-subvolume mutation, destructive cleanup or Android IPC here.
//! The caller mounts the final selection by name, never by a cached ID.
use crate::{btrfs::*, sys::*, volume::*};
use serde_json::{Value, json};
#[cfg(not(feature = "lkl"))]
use std::fs;
use std::io::{ErrorKind, Read, Result, Write};

const DIRECTORY: &str = ".canopy-recovery";
const CURRENT: &str = "decision";
const ORIGIN: &str = "initial-root";
const NEW: &str = "decision.new";
const PREFIX: &str = "@canopy-reserve-";
const LIMIT: u64 = 2048;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum Phase {
    Armed,
    Switching,
    Testing,
    Reverting,
    Returned,
    Accepted,
}
impl Phase {
    fn name(self) -> &'static str {
        match self {
            Self::Armed => "armed",
            Self::Switching => "switching",
            Self::Testing => "testing",
            Self::Reverting => "reverting",
            Self::Returned => "returned",
            Self::Accepted => "accepted",
        }
    }
    fn parse(s: &str) -> Result<Self> {
        [
            Self::Armed,
            Self::Switching,
            Self::Testing,
            Self::Reverting,
            Self::Returned,
            Self::Accepted,
        ]
        .into_iter()
        .find(|v| v.name() == s)
        .ok_or_else(|| bad("unknown recovery phase"))
    }
}
fn check(value: bool, why: &'static str) -> Result<()> {
    if value { Ok(()) } else { Err(bad(why)) }
}

fn uuid(s: &str) -> Result<String> {
    check(
        s.len() == 32
            && s.bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
            && !s.bytes().all(|c| c == b'0'),
        "invalid recovery identifier",
    )?;
    Ok(s.to_owned())
}

#[derive(Debug)]
struct Plan {
    fsid: String,
    original: String,
    snapshot: String,
    trial: String,
    slot: u64,
    phase: Phase,
}
impl Plan {
    fn parse(bytes: &[u8]) -> Result<Self> {
        let state: Value = serde_json::from_slice(bytes)?;
        check(state["schema"] == 1, "unsupported recovery record")?;
        let text = |key: &str| {
            state[key]
                .as_str()
                .ok_or_else(|| bad("incomplete recovery record"))
        };
        let plan = Self {
            fsid: uuid(text("fsid")?)?,
            original: uuid(text("original")?)?,
            snapshot: uuid(text("snapshot")?)?,
            trial: uuid(text("trial")?)?,
            slot: state["slot"]
                .as_u64()
                .ok_or_else(|| bad("missing recovery slot"))?,
            phase: Phase::parse(text("phase")?)?,
        };
        check(
            plan.original != plan.trial
                && plan.original != plan.snapshot
                && plan.trial != plan.snapshot
                && plan.slot > 0,
            "invalid recovery identities",
        )?;
        Ok(plan)
    }
    fn value(&self) -> Value {
        json!({"schema":1,"fsid":self.fsid,"original":self.original,"snapshot":self.snapshot,
            "trial":self.trial,"slot":self.slot,"phase":self.phase.name()})
    }
    fn reserve(&self) -> String {
        format!("{PREFIX}{}", self.slot)
    }
    fn trial_selected(&self, active: &Info, other: &Info) -> Result<bool> {
        let a = hex(&active.uuid);
        let b = hex(&other.uuid);
        let trial = if a == self.original && b == self.trial {
            other
        } else if b == self.original && a == self.trial {
            active
        } else {
            return Err(bad("root identities do not match recovery record"));
        };
        check(
            !active.read_only
                && !other.read_only
                && active.parent == TOP
                && other.parent == TOP
                && active.name == DATA
                && other.name == self.reserve()
                && active.id != other.id
                && hex(&trial.origin) == self.snapshot,
            "invalid root lineage",
        )?;
        Ok(a == self.trial)
    }
}

fn folder(v: &Volume) -> Result<Option<Fd>> {
    let dir = match v.top.dir(DIRECTORY) {
        Ok(dir) => dir,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let st = dir.stat()?;
    check(
        st.uid == 0 && st.mode & 0o077 == 0 && st.ino != 256 && dir.fsid()? == v.top.fsid()?,
        "unexpected recovery directory",
    )?;
    Ok(Some(dir))
}

fn baseline(v: &Volume) -> Result<Vec<u8>> {
    Ok(format!(
        "canopy-recovery/1 {} {}\n",
        hex(&v.top.fsid()?),
        hex(&v.data.info()?.uuid)
    )
    .into_bytes())
}

fn unfinished(v: &Volume, dir: &Fd) -> Result<()> {
    // The first arm may be interrupted before the initial decision is
    // published. In that case only the positively identified original
    // may start. A missing record on the trial must not imply acceptance.
    match dir.reader(ORIGIN) {
        Ok(f) => {
            let mut found = Vec::new();
            f.take(LIMIT + 1).read_to_end(&mut found)?;
            check(
                found == baseline(v)?,
                "missing decision on a non-original root",
            )
        }
        Err(e) if e.kind() == ErrorKind::NotFound => check(
            dir.names(2)?.iter().all(|n| n == NEW)
                && !v.top.names(512)?.iter().any(|n| n.starts_with(PREFIX)),
            "recovery identity missing",
        ),
        Err(e) => Err(e),
    }
}

fn decision(v: &Volume) -> Result<Option<Plan>> {
    let Some(dir) = folder(v)? else {
        return Ok(None);
    };
    let f = match dir.reader(CURRENT) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            unfinished(v, &dir)?;
            return Ok(None);
        }
        Err(e) => return Err(e),
    };
    let meta = f.stat()?;
    check(
        meta.size <= LIMIT && meta.uid == 0 && meta.mode & 0o077 == 0,
        "invalid recovery record metadata",
    )?;
    let mut bytes = Vec::new();
    f.take(LIMIT + 1).read_to_end(&mut bytes)?;
    check(
        bytes.len() as u64 == meta.size,
        "inconsistent recovery length",
    )?;
    let plan = Plan::parse(&bytes)?;
    check(
        plan.fsid == hex(&v.top.fsid()?),
        "recovery record belongs to a different filesystem",
    )?;
    Ok(Some(plan))
}

fn publish(dir: &Fd, bytes: &[u8], name: &str, before_rename: impl FnOnce()) -> Result<()> {
    if name != CURRENT {
        match dir.reader(name) {
            Ok(file) => {
                let mut stored = Vec::new();
                file.take(LIMIT + 1).read_to_end(&mut stored)?;
                return check(stored == bytes, "conflicting prior receipt");
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    // A crash before rename leaves only this unpublished temporary file.
    match dir.reader(NEW) {
        Ok(file) => {
            let st = file.stat()?;
            check(
                st.uid == 0 && st.size <= LIMIT && st.mode & 0o077 == 0,
                "unexpected temporary file",
            )?;
            drop(file);
            dir.unlink(NEW)?;
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let mut file = dir.create(NEW)?;
    file.write_all(bytes)?;
    file.sync_file()?;
    drop(file);
    before_rename();
    dir.rename(NEW, name, u32::from(name != CURRENT))?;
    dir.sync_fs()
}

fn save_with_hook(
    v: &Volume,
    plan: &mut Plan,
    phase: Phase,
    before_rename: impl FnOnce(),
) -> Result<()> {
    plan.phase = phase;
    let dir = folder(v)?.ok_or_else(|| bad("missing recovery directory"))?;
    publish(
        &dir,
        &serde_json::to_vec(&plan.value())?,
        CURRENT,
        before_rename,
    )?;
    let new = decision(v)?.ok_or_else(|| bad("missing recovery decision after sync"))?;
    check(
        new.value() == plan.value(),
        "recovery record read-back mismatch",
    )
}

fn save(v: &Volume, plan: &mut Plan, phase: Phase) -> Result<()> {
    save_with_hook(v, plan, phase, || {})
}

// Reject a visible /data, aliases of this filesystem and submounts below its
// management directory. The caller still needs an exclusive recovery boot:
// another namespace cannot be excluded by inspecting our own mount table.
#[cfg(not(feature = "lkl"))]
fn mount_check(top: &str, data: &str, root: &Fd, inspect: bool) -> Result<bool> {
    let info = fs::read_to_string("/proc/self/mountinfo")?;
    let mut found = 0;
    let mut writable = false;
    let fsid = root.fsid()?;
    let under_top = format!("{top}/");
    let under_data = format!("{data}/");
    for line in info.lines() {
        let (left, right) = line
            .split_once(" - ")
            .ok_or_else(|| bad("malformed mountinfo"))?;
        let mut fields = left.split_whitespace().skip(3);
        let path = fields.next().unwrap_or("");
        let target = fields.next().unwrap_or("");
        let mode = fields.next().unwrap_or("");
        if target == data || target.starts_with(&under_data) || target.starts_with(&under_top) {
            return Err(invalid("data tree must be offline"));
        }
        let mut source = right.split_whitespace();
        let fs = source.next();
        if target == top {
            source.next();
            let options = source.next().unwrap_or("");
            let flag = |name: &str| options.split(',').any(|o| o == name);
            writable = mode.split(',').any(|m| m == "rw")
                && flag("rw")
                && flag("notreelog")
                && !flag("nobarrier")
                && !flag("nologreplay")
                && !flag("norecovery")
                && !flag("ro");
            check(
                path == "/" && fs == Some("btrfs") && flag("subvolid=5") && (inspect || writable),
                "expected an exclusive rw Btrfs top-level mount with full commits",
            )?;
            found += 1;
        } else if fs == Some("btrfs") {
            check(
                !target.contains('\\') && Fd::root(target)?.fsid()? != fsid,
                "another Btrfs view is mounted or its identity cannot be verified",
            )?;
        }
    }
    check(found == 1, "expected one management mount")?;
    Ok(writable)
}

fn selected(v: &Volume, plan: &Plan) -> Result<bool> {
    let active = v.top.dir(DATA)?;
    let reserve = v.top.dir(&plan.reserve())?;
    check(
        active.fsid()? == v.top.fsid()? && reserve.fsid()? == v.top.fsid()?,
        "wrong filesystem",
    )?;
    plan.trial_selected(&active.info()?, &reserve.info()?)
}

fn stage(
    v: &Volume,
    previous: Option<&Plan>,
    active: &str,
    snapshot: &str,
    hook: &mut impl FnMut(&str),
) -> Result<Plan> {
    let identity = v.data.info()?;
    check(hex(&identity.uuid) == active, "stale active UUID")?;
    if let Some(old) = previous {
        let is_trial = selected(v, old)?;
        check(
            matches!(
                (old.phase, is_trial),
                (Phase::Accepted, true) | (Phase::Returned, false)
            ),
            "finish the previous trial before arming another",
        )?;
    }
    let status = v.status(ACTIVE)?;
    check(
        status["health"]["nestedSubvolumes"] == 0 && status["health"]["devices"] == 1,
        "only a single device without nested subvolumes is supported",
    )?;
    check(
        status["available"].as_u64().unwrap_or_default() > 24 << 20,
        "insufficient space to arm trial",
    )?;
    let name = status["snapshots"]
        .as_array()
        .and_then(|s| s.iter().find(|x| x["uuid"] == snapshot))
        .and_then(|s| s["name"].as_str())
        .ok_or_else(|| bad("unknown managed snapshot"))?;
    let (source, info) = v.snapshot(name)?;
    check(
        hex(&info.uuid) == snapshot && info.origin == identity.uuid && info.read_only,
        "the snapshot must be read-only and originate from the active root",
    )?;
    v.set_kept(name, snapshot, true)?;
    try_existing(v.top.mkdir(DIRECTORY))?;
    let dir = folder(v)?.ok_or_else(|| bad("missing recovery directory"))?;
    if previous.is_none() {
        publish(&dir, &baseline(v)?, ORIGIN, || {})?;
    }
    let slot = v.top.info()?.generation;
    let clone = v
        .top
        .make_subvolume(&format!("{PREFIX}{slot}"), Some(&source), false)?;
    let mut plan = Plan {
        original: hex(&identity.uuid),
        snapshot: hex(&info.uuid),
        trial: hex(&clone.uuid),
        fsid: hex(&v.top.fsid()?),
        slot,
        phase: Phase::Armed,
    };
    check(!selected(v, &plan)?, "unexpected selection while arming")?;
    if let Some(old) = previous {
        // A finalized decision and both roots are retained. A previous
        // trial never has to be destroyed in order to make a new one.
        // Preserve the current decision until its atomic replacement.
        publish(
            &dir,
            &serde_json::to_vec(&old.value())?,
            &format!("prior-{}", old.trial),
            || {},
        )?;
        hook("prior-archived");
    }
    save_with_hook(v, &mut plan, Phase::Armed, || hook("arm-before-publish"))?;
    Ok(plan)
}

fn revert(v: &Volume, p: &mut Plan, hook: &mut impl FnMut(&str)) -> Result<()> {
    let swap = selected(v, p)?;
    save(v, p, Phase::Reverting)?;
    hook("before-revert");
    if swap {
        v.top.rename(DATA, &p.reserve(), 2)?;
        v.top.sync_fs()?;
        hook("after-revert");
    }
    check(!selected(v, p)?, "original was not restored")?;
    save(v, p, Phase::Returned)
}

fn begin(v: &Volume, p: &mut Plan, hook: &mut impl FnMut(&str)) -> Result<&'static str> {
    let trial = selected(v, p)?;
    match p.phase {
        Phase::Armed if !trial => {
            // A durable intent must precede the exchange, and an attempted
            // boot must be spent before releasing the selected root.
            save_with_hook(v, p, Phase::Switching, || hook("intent-before-publish"))?;
            hook("before-exchange");
            v.top.rename(DATA, &p.reserve(), 2)?;
            hook("exchange-before-sync");
            v.top.sync_fs()?;
            hook("after-exchange");
            check(selected(v, p)?, "could not select trial")?;
            save(v, p, Phase::Testing)?;
            hook("before-trial-mount");
            Ok("try-once")
        }
        Phase::Switching | Phase::Testing | Phase::Reverting => {
            revert(v, p, hook)?;
            Ok("auto-return")
        }
        Phase::Returned if !trial => Ok("original"),
        Phase::Accepted if trial => Ok("accepted"),
        _ => Err(bad("phase and subvolume identity disagree")),
    }
}

#[cfg(not(feature = "lkl"))]
pub(crate) fn run_at(
    top: &str,
    data: &str,
    args: &[&str],
    hook: impl FnMut(&str),
) -> Result<Value> {
    if unsafe { libc::geteuid() } != 0 {
        return err(libc::EPERM);
    }
    let fd = Fd::root(top)?;
    let root = fd.stat()?;
    check(
        root.uid == 0 && root.mode & 0o022 == 0 && fd.info()?.id == TOP,
        "expected a root-owned Btrfs top level",
    )?;
    let lease = fs::File::open(top)?;
    lease
        .try_lock()
        .map_err(|_| bad("another operation holds the management lock"))?;
    let writable = mount_check(top, data, &fd, args == ["status"])?;
    // Keep the management lock in this scope until the decision completes.
    apply(Volume::open(fd, None, true)?, writable, args, hook)
}

// The private LKL process has exactly one disk and one top-level mount.
// The caller holds the host image lock through final unmount and fdatasync.
// Never feed a guest descriptor to host mountinfo or flock.
#[cfg(feature = "local-recovery")]
pub(crate) fn in_guest(root: &Fd, args: &[&str]) -> Result<Value> {
    check(
        root.info()?.id == TOP && root.stat()?.uid == 0 && root.stat()?.mode & 0o022 == 0,
        "invalid guest management root",
    )?;
    apply(
        Volume::open(root.reopen()?, None, true)?,
        true,
        args,
        |_| {},
    )
}

fn apply(v: Volume, writable: bool, args: &[&str], mut hook: impl FnMut(&str)) -> Result<Value> {
    let mut current = decision(&v)?;
    let action = match args {
        ["status"] => "inspect",
        ["arm", id, point] => {
            current = Some(stage(&v, current.as_ref(), id, point, &mut hook)?);
            "armed"
        }
        ["pre-mount"] => match current.as_mut() {
            Some(p) => begin(&v, p, &mut hook)?,
            None => "no-trial",
        },
        [cmd @ ("accept" | "return"), uuid] => {
            let p = current
                .as_mut()
                .ok_or_else(|| invalid("no trial to resolve"))?;
            check(*uuid == p.trial, "stale trial UUID")?;
            let active = selected(&v, p)?;
            if *cmd == "accept" {
                check(
                    active && matches!(p.phase, Phase::Testing | Phase::Accepted),
                    "trial is not running",
                )?;
                save_with_hook(&v, p, Phase::Accepted, || hook("accept-before-publish"))?;
                hook("accepted");
                "accepted"
            } else {
                revert(&v, p, &mut hook)?;
                "returned"
            }
        }
        _ => {
            return Err(invalid(
                "recovery status | arm ACTIVE_UUID SNAPSHOT_UUID | pre-mount | accept TRIAL_UUID | return TRIAL_UUID",
            ));
        }
    };
    let active = v.top.dir(DATA)?.info()?;
    let mut out = json!({"action":action,"active_id":active.id,"active_uuid":hex(&active.uuid),
        "mount_by_name":DATA, "default_changed":false,"formatted":false});
    if let Some(plan) = current {
        out["trial_active"] = json!(selected(&v, &plan)?);
        out["alternate_name"] = json!(plan.reserve());
        out["decision"] = plan.value();
    }
    if args == ["status"] {
        let mut status = v.status(ACTIVE)?;
        for field in ["snapshots", "health", "available", "total"] {
            out[field] = status[field].take();
        }
        out["mount_options_allow_writes"] = json!(writable);
    }
    Ok(out)
}

#[cfg(not(feature = "lkl"))]
pub(crate) fn command(args: &[&str]) -> Result<Option<Value>> {
    const HELP: &str = "Canopy Recovery 0.1.0 · experimental offline Btrfs controller\n\
Requires exclusive recovery, /data unmounted, top level at /mnt/canopy.\n\
Changes require an existing read-write top-level mount with notreelog.\n\
  status                            inspect roots and snapshot UUIDs\n\
  arm ACTIVE_UUID SNAPSHOT_UUID    prepare one writable clone\n\
  pre-mount                         select once per boot, before /data\n\
  accept TRIAL_UUID                 keep a verified trial before the next pre-mount\n\
  return TRIAL_UUID                 select the original, retain the clone\n\
Use the literal mount name @userdata. Stop on any nonzero exit status.\n\
Do not use on a running system. See docs/offline-recovery.md.";
    match args {
        [] | ["--help"] => {
            println!("{HELP}");
            Ok(None)
        }
        ["--version"] => {
            println!("Canopy Recovery 0.1.0");
            Ok(None)
        }
        ["status"] | ["pre-mount"] | ["arm", _, _] | ["accept" | "return", _] => {
            run_at("/mnt/canopy", "/data", args, |_| {}).map(Some)
        }
        _ => Err(invalid("unknown offline command, see --help")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn item(name: &str, uuid: u8, origin: u8) -> Info {
        Info {
            name: name.into(),
            id: 256 + u64::from(uuid),
            parent: 5,
            uuid: [uuid; 16],
            origin: [origin; 16],
            generation: 7,
            created: 0,
            read_only: false,
        }
    }
    #[test]
    fn malformed_receipts_or_ambiguous_roots_are_never_exchanged() {
        let p = Plan {
            fsid: hex(&[1; 16]),
            original: hex(&[2; 16]),
            snapshot: hex(&[3; 16]),
            trial: hex(&[4; 16]),
            slot: 111,
            phase: Phase::Switching,
        };
        let raw = serde_json::to_vec(&p.value()).unwrap();
        assert_eq!(Plan::parse(&raw).unwrap().value(), p.value());
        for bad in [b"{}".as_slice(), &raw[..raw.len() - 2]] {
            assert!(Plan::parse(bad).is_err());
        }
        let mut altered = p.value();
        for phase in ["boot", "", "incomplete"] {
            altered["phase"] = json!(phase);
            assert!(Plan::parse(&serde_json::to_vec(&altered).unwrap()).is_err());
        }
        let mut other = item(&p.reserve(), 4, 3);
        assert!(!p.trial_selected(&item(DATA, 2, 0), &other).unwrap());
        assert!(
            p.trial_selected(&item(DATA, 4, 3), &item(&p.reserve(), 2, 0))
                .unwrap()
        );
        other.origin = [22; 16];
        assert!(p.trial_selected(&item(DATA, 2, 0), &other).is_err());
        assert!(
            p.trial_selected(&item(DATA, 2, 0), &item(&p.reserve(), 2, 0))
                .is_err()
        );
    }
}
