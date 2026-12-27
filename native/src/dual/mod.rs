// SPDX-License-Identifier: GPL-2.0-only
//! Opt-in, fixed-geometry RMX3701 module. The APK cannot enroll a phone.
mod profile;
use canopy::{
    extent_record::Boundary,
    pool_map,
    split::{BLOCK, Layout},
};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{self, Result},
    os::unix::fs::FileExt,
    path::Path,
    process::Command,
};
const RAW: &str = "/dev/block/sda14";
const BASE: &str = "/data/adb/canopy-dual";
fn bad(message: &'static str) -> io::Error {
    io::Error::other(message)
}
fn require(ok: bool, message: &'static str) -> Result<()> {
    if ok { Ok(()) } else { Err(bad(message)) }
}
fn text(path: &str) -> Result<String> {
    Ok(fs::read_to_string(path)?.trim().to_owned())
}
fn sys(rc: i32) -> Result<()> {
    if rc < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
fn tool(path: &str, args: &[&str]) -> Result<String> {
    let r = Command::new(path).args(args).output()?;
    require(r.status.success(), "profile tool failed")?;
    Ok(String::from_utf8_lossy(&r.stdout).trim().to_owned())
}
mod pool;
mod transaction;
use std::{
    io::{BufRead, Read, Write},
    os::fd::AsRawFd,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
};
const TXN: &str = "/data/adb/canopy-dual/pending.json";
const READY: &str = "/data/adb/canopy-dual/current.json";
const RESULT: &str = "/data/adb/canopy-dual/last-boot.json";

fn save(path: &str, v: &Value) -> Result<()> {
    let tick = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| bad("clock unavailable"))?
        .as_nanos();
    let tmp = format!("{BASE}/.write-{}-{tick}", std::process::id());
    let mut f = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?;
    writeln!(f, "{v}")?;
    f.sync_all()?;
    fs::rename(tmp, path)?;
    File::open(BASE)?.sync_all()
}
fn load(path: &str) -> Result<Value> {
    let m = fs::symlink_metadata(path)?;
    require(
        m.is_file() && m.len() < 32768 && m.uid() == 0 && m.mode() & 0o077 == 0 && m.nlink() == 1,
        "unsafe or missing state",
    )?;
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}
fn string<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v[key].as_str().ok_or_else(|| bad("state field missing"))
}
fn lock() -> Result<File> {
    require(unsafe { libc::geteuid() } == 0, "requires authorized root")?;
    for d in ["/data/adb", BASE, pool::MNT] {
        crate::lab::check_private(d)?;
    }
    let file = File::open(BASE)?;
    file.try_lock()
        .map_err(|_| bad("another storage operation is active"))?;
    crate::lab::private_namespace()?;
    Ok(file)
}
fn binding(state: &Value, p: &profile::Profile) -> Result<()> {
    require(
        state["seq"] == p.seq && state["target"] == p.k && state["old"] == p.prev,
        "stale transaction",
    )?;
    pool::uuid(string(state, "uuid")?)?;
    Ok(())
}
fn ready(p: &profile::Profile) -> Result<Value> {
    require(
        p.k > 0 && !Path::new(TXN).try_exists()?,
        "volume offline or pending handoff",
    )?;
    let state = load(READY)?;
    binding(&state, p)?;
    require(state["phase"] == "ready", "not ready")?;
    Ok(state)
}
fn sync_data() -> Result<()> {
    let root = File::open("/data")?;
    sys(unsafe { libc::syncfs(root.as_raw_fd()) })
}
fn settle(dm: &str, k: u32) -> Result<()> {
    for i in 0..3 {
        if profile::confirm_size(dm, k, true).is_ok() {
            return Ok(());
        }
        save(&format!("{BASE}/sync.json"), &json!({"k":k,"pass":i}))?;
        sync_data()?;
    }
    profile::confirm_size(dm, k, true)?;
    Ok(())
}
fn boot() -> Result<Value> {
    let p = profile::inspect()?;
    if p.k == 0 {
        require(
            !Path::new(TXN).try_exists()? && !Path::new(READY).try_exists()?,
            "unresolved handoff",
        )?;
        return Ok(json!({"status":"not-deployed"}));
    }
    let cancelled = transaction::cancel_unstarted(&p)?;
    let pending = Path::new(TXN).try_exists()?;
    let mut v = if pending { load(TXN)? } else { ready(&p)? };
    binding(&v, &p)?;
    let boot = text("/proc/sys/kernel/random/boot_id")?;
    if pending {
        require(
            string(&v, "boot")? != boot
                && matches!(string(&v, "phase")?, "published" | "creating" | "shrunk"),
            "reboot or inspection needed",
        )?;
        if v["phase"] == "shrunk" {
            v["phase"] = json!("published");
            save(TXN, &v)?;
        }
    }
    settle(&p.dm, p.k)?;
    let health = pool::mounted(&mut v, pending, |vol| {
        vol.top.sync_fs()?;
        vol.top.health()
    })?;
    require(
        health["devices"] == 1
            && health["deviceErrors"]
                .as_object()
                .is_some_and(|h| h.len() == 5 && h.values().all(|n| n == 0)),
        "device stats need review",
    )?;
    // Always exercise a second open before recording the handoff.
    pool::mounted(&mut v, false, |vol| vol.top.sync_fs())?;
    let action = if cancelled {
        "cancelled-untouched"
    } else if pending {
        if p.prev == 0 {
            "initialized"
        } else if p.prev < p.k {
            "btrfs-grown"
        } else {
            "f2fs-grown"
        }
    } else {
        "reopened"
    };
    let uptime = text("/proc/uptime")?
        .split_whitespace()
        .next()
        .and_then(|n| n.parse::<f64>().ok())
        .ok_or_else(|| bad("clock"))?;
    let report = json!({"status":"ready","action":action,"active":p.k,"sequence":p.seq,
        "uptimeMs":(uptime*1000.0) as u64,
        "verifiedRecords":256,"boot":boot,"health":health,"checkpointPairs":2,
        "scanNs":p.observer["scanNs"],"atMountNs":p.observer["mountNs"],
        "prePublicationNs":p.observer["ufsNs"],"cleanUnmount":p.observer["cleanUnmount"]});
    if pending {
        v["phase"] = json!("ready");
        save(READY, &v)?;
    }
    save(RESULT, &report)?;
    if pending {
        fs::remove_file(TXN)?;
        File::open(BASE)?.sync_all()?;
    }
    sync_data()?;
    Ok(report)
}
fn status() -> Result<Value> {
    let p = profile::inspect()?;
    let mut v = ready(&p)?;
    let mut result = load(RESULT)?;
    require(
        result["boot"] == text("/proc/sys/kernel/random/boot_id")?
            && result["sequence"] == p.seq
            && result["active"] == p.k
            && result["status"] == "ready",
        "boot not confirmed",
    )?;
    let free = pool::mounted(&mut v, false, |v| Ok(v.top.space()?.available))?;
    result.as_object_mut().unwrap().remove("boot");
    result["btrfsAvailableBytes"] = json!(free);
    result["androidAvailableBytes"] = json!(p.free);
    Ok(result)
}
fn number(s: &str) -> Result<u32> {
    s.parse::<u32>()
        .map_err(|_| bad("invalid requested capacity"))
}
fn apply(args: &[&str]) -> Result<Value> {
    let [old, seq, new] = args else {
        return Err(bad("expected source, sequence, target"));
    };
    let current = status()?;
    let old = number(old)?;
    let seq = seq.parse::<u64>().map_err(|_| bad("expected generation"))?;
    require(
        current["active"] == old && current["sequence"] == seq,
        "stale plan",
    )?;
    transaction::stage(old, seq, number(new)?, false)
}
fn request() -> Result<Option<Value>> {
    let mut stdin = io::stdin().lock();
    let mut msg = Vec::new();
    (&mut stdin).take(4096).read_until(b'\n', &mut msg)?;
    require(msg.last() == Some(&b'\n'), "truncated request")?;
    let args: Vec<String> = serde_json::from_slice(&msg)?;
    let a = args.iter().map(String::as_str).collect::<Vec<_>>();
    match a.as_slice() {
        ["capacity-check"] => status().map(Some),
        ["capacity-apply", rest @ ..] => apply(rest).map(Some),
        ["capacity-reboot", sequence] => {
            let pending = load(TXN)?;
            let seq = sequence
                .parse::<u64>()
                .map_err(|_| bad("invalid sequence"))?;
            require(
                pending["phase"] == "published"
                    && pending["seq"] == seq
                    && pending["boot"] == text("/proc/sys/kernel/random/boot_id")?,
                "no verified boundary awaiting reboot",
            )?;
            let k = pending["old"]
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| bad("invalid source"))?;
            let target = pending["target"]
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| bad("invalid target"))?;
            require(
                k > 0
                    && k <= canopy::extent_record::MAX_GIB
                    && transaction::read_vote(k)?
                        == canopy::extent_record::Vote::Selected(
                            Boundary {
                                sequence: seq,
                                previous: k,
                                active: target,
                            },
                            true,
                        ),
                "pending record no longer matches",
            )?;
            sync_data()?;
            let result = Command::new("/system/bin/svc")
                .args(["power", "reboot"])
                .status()?;
            require(result.success(), "normal reboot requested, system refused")?;
            Ok(Some(json!({"status":"reboot-requested"})))
        }
        ["pool", cmd @ ..] if !cmd.is_empty() && cmd[0] != "grow" => {
            let p = profile::inspect()?;
            let mut state = ready(&p)?;
            let report = load(RESULT)?;
            require(
                report["status"] == "ready"
                    && report["sequence"] == p.seq
                    && report["boot"] == text("/proc/sys/kernel/random/boot_id")?,
                "boot not confirmed",
            )?;
            pool::mounted(&mut state, false, |v| crate::op(v, cmd, &mut stdin))
        }
        _ => Err(bad("unsupported request")),
    }
}
pub fn command(args: &[&str]) -> Result<Option<Value>> {
    if args == ["audit"] {
        return profile::probe().map(Some);
    }
    let _lock = lock()?;
    match args {
        ["eligible"] => {
            let p = profile::inspect()?;
            profile::eligible(&p)?;
            Ok(Some(json!({"eligible":true})))
        }
        ["boot"] => boot().map(Some),
        ["status"] => status().map(Some),
        ["request"] => request(),
        ["prepare-first-256"] => transaction::stage(0, 0, 256, true).map(Some),
        ["adjust", values @ ..] => apply(values).map(Some),
        _ => Err(bad("unsupported dual-volume request")),
    }
}
