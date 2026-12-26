// SPDX-License-Identifier: GPL-2.0-only
//! Native restart exercise on RMX3701. Every persistent object belongs to
//! this explicit test. No Android app files, host block paths, network, reboot
//! calls, boot partition writes or implicit provisioning are supported.
use super::*;
use crate::{
    recovery_sample::{change_version, check_snapshot, verify},
    restart_data::{RECORDS, ledger, mark, stored, update, witness},
    sys::{Fd, u64at},
    volume::{Volume, hex, layout},
};
use std::{io::ErrorKind, os::unix::fs::FileExt, time::Instant};

const HOME: &str = "/data/adb/canopy-native-lab";
const STAGE: &str = "/data/adb/canopy-native-lab/mount";
const SEED: &str = "/data/adb/modules/canopy_native_lab/seed.sparse";
const STATE: &str = "journal.json";
const NEXT: &str = "journal.next";
const DISK: &str = "/data/adb/canopy-native-lab/volume.raw";
const LABEL: &str = "kernel-baseline";
const LIMIT: u64 = 16384;

fn clock_ms() -> Result<u64> {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    call(unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut t) })?;
    Ok((t.tv_sec * 1000 + t.tv_nsec / 1_000_000) as u64)
}
fn private(file: &File) -> Result<()> {
    let m = file.metadata()?;
    ensure(
        m.is_file() && m.uid() == 0 && m.nlink() == 1 && m.mode() & 0o022 == 0,
        "unexpected owner, links or mode",
    )
}
fn read_fixed(name: &str) -> Result<File> {
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(name)?;
    private(&file)?;
    Ok(file)
}
fn load(dir: &Fd) -> Result<Value> {
    let file = dir.reader(STATE)?;
    let st = file.stat()?;
    ensure(
        st.mode & 0o077 == 0 && st.uid == 0 && st.size < LIMIT,
        "invalid native test journal",
    )?;
    let mut body = Vec::new();
    file.take(LIMIT).read_to_end(&mut body)?;
    ensure(body.len() as u64 == st.size, "journal changed during open")?;
    let j: Value = serde_json::from_slice(&body)?;
    ensure(
        j["schema"] == "canopy-native-1"
            && matches!(j["status"].as_str(), Some("ready" | "pending" | "complete"))
            && j["sequence"].as_u64().is_some_and(|s| s <= 1000),
        "unknown native test state",
    )?;
    Ok(j)
}
fn publish(dir: &Fd, j: &Value) -> Result<()> {
    let body = serde_json::to_vec(j)?;
    ensure((body.len() as u64) < LIMIT, "journal overflow")?;
    match dir.reader(NEXT) {
        Ok(tmp) => {
            let m = tmp.stat()?;
            ensure(
                m.uid == 0 && m.mode & 0o077 == 0,
                "unexpected unfinished file",
            )?;
            drop(tmp);
            dir.unlink(NEXT)?;
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let mut file = dir.create(NEXT)?;
    file.write_all(&body)?;
    file.sync_file()?;
    drop(file);
    dir.rename(NEXT, STATE, 0)?;
    dir.sync_file()?;
    ensure(load(dir)? == *j, "journal readback differs")
}
fn open_folder(new: bool) -> Result<Fd> {
    check_private("/data/adb")?;
    if new {
        let mut make = fs::DirBuilder::new();
        make.mode(0o700);
        make.create(HOME)?;
        make.create(STAGE)?;
        File::open("/data/adb")?.sync_all()?;
    }
    for d in [HOME, STAGE] {
        check_private(d)?;
        ensure(fs::canonicalize(d)? == Path::new(d), "aliased test path")?;
    }
    ensure(
        fs::read_dir(STAGE)?.next().is_none(),
        "test mount target is not empty",
    )?;
    let dir = Fd::root(HOME)?;
    call(unsafe { libc::flock(dir.number(), libc::LOCK_EX | libc::LOCK_NB) })
        .ctx("another native test is active")?;
    let mut stat = std::mem::MaybeUninit::<libc::statfs>::uninit();
    call(unsafe { libc::fstatfs(dir.number(), stat.as_mut_ptr()) })?;
    let stat = unsafe { stat.assume_init() };
    ensure(
        stat.f_type as u32 == 0xf2f52010,
        "expected an F2FS backing directory",
    )?;
    if new {
        ensure(
            stat.f_bavail.saturating_mul(stat.f_bsize) > 4u64 << 30,
            "insufficient space",
        )?;
    }
    Ok(dir)
}
fn create_disk() -> Result<File> {
    let mut data = Vec::new();
    read_fixed(SEED)?
        .take(sparse::ROOM as u64 + 1)
        .read_to_end(&mut data)?;
    let f = File::options()
        .read(true)
        .write(true)
        .mode(0o600)
        .create_new(true)
        .open(DISK)?;
    sparse::unpack(&data, &f)?;
    f.sync_all()?;
    Ok(f)
}
fn existing(j: &Value) -> Result<File> {
    let file = File::options()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(DISK)?;
    private(&file)?;
    let m = file.metadata()?;
    ensure(
        m.ino() == j["inode"] && m.len() == sparse::SIZE && m.mode() & 0o077 == 0,
        "wrong private image",
    )?;
    let mut sb = [0u8; 4096];
    file.read_exact_at(&mut sb, 65536)?;
    ensure(
        &sb[64..72] == b"_BHRfS_M"
            && &sb[299..310] == b"CANOPY_LAB\0"
            && hex(&sb[32..48]) == j["fsid"]
            && u64at(&sb, 112) == sparse::SIZE
            && u64at(&sb, 136) == 1,
        "wrong lab filesystem",
    )?;
    Ok(file)
}
fn open_volume() -> Result<Volume> {
    Volume::open(Fd::root(TOP)?, None, true)
}
fn create_layout(file: &File) -> Result<Value> {
    let root = Fd::root(TOP)?;
    ensure(root.names(2)?.is_empty(), "seed not empty")?;
    layout(&root)?;
    let pick = trial::action(&["pre-mount"])?;
    ensure(pick["action"] == "no-trial", "unexpected trial")?;
    let data = trial::mount_active(&pick, 0)?;
    let v = open_volume()?;
    change_version(1)?;
    update(&data.dir("user")?, "ledger", &ledger(RECORDS), true)?;
    let (name, snap) = v.save(LABEL)?;
    v.set_kept(&name, &hex(&snap.uuid), true)?;
    change_version(2)?;
    update(&data.dir("user")?, "ledger", &ledger(RECORDS), true)?;
    verify(&data, 2)?;
    check_snapshot(&v)?;
    let state = json!({"schema":"canopy-native-1","status":"ready","sequence":0,
        "disk_bytes":sparse::SIZE,"inode":file.metadata()?.ino(),"fsid":hex(&data.fsid()?),
        "original":hex(&data.info()?.uuid),"snapshot":hex(&snap.uuid),"health":trial::healthy(&v)?});
    data.sync_fs()?;
    drop(data);
    umount("/data")?;
    Ok(state)
}
fn verify_layout(j: &Value) -> Result<Value> {
    let s = trial::action(&["status"])?;
    let v = open_volume()?;
    let (_, info) = check_snapshot(&v)?;
    ensure(
        hex(&v.top.fsid()?) == j["fsid"]
            && info.id == 257
            && hex(&info.uuid) == j["snapshot"]
            && hex(&info.origin) == j["original"]
            && s["snapshots"][0]["label"] == LABEL,
        "different test volume",
    )?;
    trial::healthy(&v)?;
    Ok(s)
}
fn arm(dir: &Fd, j: &mut Value, before: &Value, boot: &str, kind: &str) -> Result<Value> {
    let number = j["sequence"].as_u64().unwrap() as u32 + 1;
    let candidate = kind == "trial";
    ensure(
        number <= 1000 && before["active_uuid"] == j["original"] && before["active_id"] == 256,
        "unresolved test, or iteration limit",
    )?;
    let v = open_volume()?;
    verify(&v.data, 2)?;
    if candidate {
        ensure(v.top.names(64)?.len() < 48, "test reserve limit")?;
    }
    let phase = before["decision"]["phase"].as_str().unwrap_or("normal");
    ensure(
        matches!(phase, "normal" | "returned"),
        "not ready to start a test",
    )?;
    drop(v);
    j["status"] = json!("pending");
    j["sequence"] = json!(number);
    j["kind"] = json!(kind);
    j["armed_in"] = json!(boot);
    j["intent_ms"] = json!(clock_ms()?);
    j["ready"] = Value::Null;
    j["last"] = Value::Null;
    publish(dir, j)?;
    if candidate {
        let orig = j["original"].as_str().ok_or_else(|| bad("missing root"))?;
        let snap = j["snapshot"]
            .as_str()
            .ok_or_else(|| bad("missing snapshot"))?;
        trial::action(&["arm", orig, snap])?;
    }
    let pick = trial::action(&["pre-mount"])?;
    ensure(
        pick["action"]
            == if candidate {
                "try-once"
            } else if phase == "normal" {
                "no-trial"
            } else {
                "original"
            },
        "wrong choice",
    )?;
    let data = trial::mount_active(&pick, if candidate { 1 } else { 2 })?;
    if candidate {
        change_version(3)?;
    }
    verify(&data, if candidate { 3 } else { 2 })?;
    let user = data.dir("user")?;
    mark(&data, number)?;
    update(&user, "ledger", &ledger(RECORDS), true)?;
    data.sync_fs()?;
    let marker = witness(&data)?;
    ensure(
        stored(&data)? == RECORDS && marker["boot_count"] == number,
        "durable witness missing",
    )?;
    let ready = json!({"sequence":number,"id":data.info()?.id,"mode":kind,
        "witness_bytes":marker["bytes"],"committed":RECORDS,"mount":"/data","direct_io":true});
    j["ready"] = ready.clone();
    publish(dir, j)?;
    update(&user, "ledger", &ledger(RECORDS + 1), false)?;
    ensure(stored(&data)? == RECORDS + 1, "replacement not visible")?;
    let event = json!({"ready":ready,"visible":RECORDS+1,"dirty":true,"mounted":true,"kernel":"native","android_data_replaced":false});
    println!("CANOPY_NATIVE_READY {event}");
    std::io::stdout().flush()?;
    // This waiting window is available only to an explicit foreground test.
    // No reboot code exists in the module or its boot path.
    std::thread::sleep(std::time::Duration::from_secs(15));
    drop(user);
    drop(data);
    umount("/data")?;
    Ok(json!({"waiting_for_reboot":true,"sequence":number,"clean_unmount":true}))
}

fn restore(j: &Value, before: &Value) -> Result<Value> {
    let input = before["decision"]["phase"].as_str().unwrap_or("normal");
    // A reboot between creating a candidate and starting the foreground
    // exercise must not *start* an unused trial during boot recovery.
    if input == "armed" {
        let id = before["decision"]["trial"]
            .as_str()
            .ok_or_else(|| bad("missing trial"))?;
        trial::action(&["return", id])?;
    }
    let selected = trial::action(&["pre-mount"])?;
    ensure(
        selected["active_uuid"] == j["original"] && selected["active_id"] == 256,
        "original not restored",
    )?;
    let data = trial::mount_active(&selected, 2)?;
    let v = open_volume()?;
    let health = trial::healthy(&v)?;
    let baseline = check_snapshot(&v)?.1.id;
    let records = stored(&data)?;
    let candidate = j["kind"] == "trial";
    let active_mark = witness(&data)?;
    let other = if let Some(name) = selected["alternate_name"].as_str() {
        let d = v.top.dir(name)?;
        let id = d.info()?.id;
        // A power cut during a non-atomic payload update can leave the
        // failed clone incomplete. Preserve it without blocking a sound
        // original. Do not claim that such a clone was verified.
        let report = (|| -> Result<Value> {
            let version = if verify(&d, 3).is_ok() {
                3
            } else {
                verify(&d, 1)?;
                1
            };
            Ok(
                json!({"id":id,"verified":true,"version":version,"records":stored(&d)?,"proof":witness(&d)?}),
            )
        })();
        report.unwrap_or_else(|_| json!({"id":id,"verified":false}))
    } else {
        Value::Null
    };
    let target = if candidate {
        &other["proof"]
    } else {
        &active_mark
    };
    let proof = target["verified"] == true
        && target["boot_count"] == j["sequence"]
        && target["bytes"] == j["ready"]["witness_bytes"]
        && j["ready"]["sequence"] == j["sequence"];
    let summary = json!({"mode":j["kind"],"phase":input,"action":selected["action"],
        "sequence":j["sequence"],"active_before":before["active_id"],"active_after":data.info()?.id,
        "mounted":"/data","version":2,"records":records,"snapshot_id":baseline,
        "snapshot_verified":true,"same_boot_retry":true,"verified_mount":true,"health":health,
        "alternate":other,"proof_matched":proof,"ordinary_records_exact":records==RECORDS,
        "confirmed_bytes":u64::from(RECORDS)*4096,"flushed_before_interruption":j["ready"]["committed"]});
    drop(data);
    umount("/data")?;
    Ok(summary)
}

pub(crate) fn native_case(op: &str) -> Result<Value> {
    ensure(
        matches!(op, "init" | "ordinary" | "trial" | "boot" | "status"),
        "unknown native test",
    )?;
    ensure(
        unsafe { libc::geteuid() } == 0
            && std::process::id() != 1
            && fs::read_to_string("/proc/sys/kernel/osrelease")?.trim()
                == "5.10.276-android12-9-o-ds"
            && fs::read_to_string("/proc/self/mountinfo")?
                .lines()
                .any(|l| l.split_whitespace().nth(4) == Some("/data") && l.contains(" - f2fs ")),
        "requires the RMX3701 F2FS host with the tested native driver",
    )?;
    let start = Instant::now();
    let uptime = clock_ms()?;
    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
    let boot = boot.trim();
    ensure(boot.len() == 36, "unavailable boot identity")?;
    let fresh = op == "init";
    let dir = open_folder(fresh)?;
    let mut j = if fresh { Value::Null } else { load(&dir)? };
    if op == "status" {
        j.as_object_mut().unwrap().remove("armed_in");
        return Ok(j);
    }
    if op == "boot" {
        if j["status"] != "pending" || j["armed_in"] == boot {
            return Ok(json!({"action":"skip","reason":"not pending or still the same boot"}));
        }
        ensure(
            j["armed_in"].as_str().is_some_and(|s| s.len() == 36)
                && matches!(j["kind"].as_str(), Some("ordinary" | "trial")),
            "invalid pending trial",
        )?;
    } else if !fresh {
        ensure(
            j["status"] != "pending",
            "pending reboot, refusing another operation",
        )?;
    }
    let f = if fresh { create_disk()? } else { existing(&j)? };
    f.try_lock().map_err(|_| bad("test disk busy"))?;
    let device = attach(&f, STAGE).ctx("attach local native test disk")?;
    let result = if fresh {
        j = create_layout(&f)?;
        j.clone()
    } else {
        let before = verify_layout(&j)?;
        if op == "boot" {
            restore(&j, &before)?
        } else {
            arm(&dir, &mut j, &before, boot, op)?
        }
    };
    umount(TOP)?;
    drop(device);
    f.sync_all()?;
    if fresh {
        publish(&dir, &j)?;
    }
    if op == "boot" {
        j["status"] = json!("complete");
        j.as_object_mut().unwrap().remove("armed_in");
        j["last"] = result;
        j["last"]["uptime_ms"] = json!(uptime);
        j["last"]["elapsed_ms"] = json!(start.elapsed().as_millis());
        j["last"]["different_boot"] = json!(true);
        j["last"]["native_driver"] = json!(true);
        j["last"]["unmounted_after_verification"] = json!(true);
        j["last"]["android_data_replaced"] = json!(false);
        j["last"]["allocated_bytes"] = json!(f.metadata()?.blocks() * 512);
        publish(&dir, &j)?;
        return Ok(j["last"].clone());
    }
    Ok(result)
}
