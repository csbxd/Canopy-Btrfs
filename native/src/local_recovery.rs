// SPDX-License-Identifier: GPL-2.0-only
//! One persistent, synthetic Btrfs disk in the app's early-boot storage.
//! Accept only a fixed filename, with no block-device or host mount API.
use crate::{
    lkl,
    recovery::in_guest,
    recovery_sample::{POLICY, ROLES, bytes, check_snapshot, ensure, verify},
    sys::*,
    volume::*,
};
use serde_json::{Value, json};
use std::{
    fs::{self, File, OpenOptions},
    io::{Error, Read, Result, Write},
    os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt},
};
#[path = "preboot/sparse.rs"]
mod sparse;

const DISK: &str = "volume.raw";
const SEED: &str = "seed.sparse";
const LABEL: &str = "power-baseline";
const USER: &str = "user";
const RECORDS: u32 = 256;
fn owned(file: &File) -> Result<()> {
    let st = file.metadata()?;
    ensure(
        st.is_file()
            && st.uid() == unsafe { libc::geteuid() }
            && st.nlink() == 1
            && st.mode() & 0o077 == 0,
        "expected a single private file",
    )
}
fn new_file(path: &str) -> Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}
fn disk(f: &File) -> Result<()> {
    owned(f)?;
    ensure(
        f.metadata()?.len() == sparse::SIZE,
        "unexpected volume geometry",
    )?;
    let mut sb = [0u8; 4096];
    f.read_exact_at(&mut sb, 65536)?;
    ensure(
        &sb[64..72] == b"_BHRfS_M"
            && &sb[299..310] == b"CANOPY_LAB\0"
            && u64at(&sb, 112) == sparse::SIZE
            && u64at(&sb, 136) == 1
            && u32at(&sb, 144) == 4096
            && u32at(&sb, 148) == 16384,
        "not the local test volume",
    )
}
fn ledger(count: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(count as usize * 4096);
    for i in 1..=count {
        let row = format!("Canopy ledger / {i:08} / {count:08}\n");
        out.extend_from_slice(&row.as_bytes().repeat(160)[..4096]);
    }
    out
}
fn stored(dir: &Fd) -> Result<u32> {
    let mut data = Vec::new();
    dir.dir(USER)?
        .reader("ledger")?
        .take(257 * 4096 + 1)
        .read_to_end(&mut data)?;
    if data == ledger(RECORDS) {
        Ok(RECORDS)
    } else if data == ledger(RECORDS + 1) {
        Ok(RECORDS + 1)
    } else {
        Err(bad("missing, mixed or incomplete records"))
    }
}
fn update(dir: &Fd, name: &str, data: &[u8], sync: bool) -> Result<()> {
    let mut f = dir.create("incoming")?;
    f.write_all(data)?;
    if sync {
        f.sync_file()?;
    }
    drop(f);
    dir.rename("incoming", name, 0)?;
    if sync {
        dir.sync_file()?;
    }
    Ok(())
}
fn write_sample(v: &Volume, which: usize) -> Result<()> {
    v.policy(POLICY[which - 1])?;
    for role in ROLES {
        try_existing(v.data.mkdir(role))?;
        let d = v.data.dir(role)?;
        update(&d, "state", format!("{role}/{which}").as_bytes(), true)?;
    }
    update(&v.data, "payload", &bytes(which), true)?;
    update(&v.data.dir(USER)?, "ledger", &ledger(RECORDS), true)?;
    v.data.sync_fs()?;
    verify(&v.data, which)?;
    ensure(stored(&v.data)? == RECORDS, "initial ledger not committed")
}
fn view(root: &Fd) -> Result<Volume> {
    Volume::open(root.reopen()?, None, true)
}
fn state(root: &Fd) -> Result<Value> {
    let v = view(root)?;
    let (_, snapshot) = check_snapshot(&v)?;
    let status = in_guest(root, &["status"])?;
    ensure(
        status["snapshots"][0]["label"] == LABEL && snapshot.id == 257,
        "unexpected baseline",
    )?;
    let health = v.data.health()?;
    ensure(
        health["devices"] == 1
            && health["sectorSize"] == 4096
            && health["nodeSize"] == 16384
            && health["deviceErrors"]
                == json!({"read":0,"write":0,"generation":0,"corruption":0,"flush":0}),
        "unhealthy Btrfs test volume",
    )?;
    let active = v.data.info()?;
    let version = if snapshot.origin == active.uuid { 2 } else { 3 };
    let payload = verify(&v.data, version)?;
    let rows = stored(&v.data)?;
    let alt = if let Some(name) = status["alternate_name"].as_str() {
        let d = root.dir(name)?;
        let which = if version == 3 {
            2
        } else if verify(&d, 3).is_ok() {
            3
        } else {
            1
        };
        verify(&d, which)?;
        json!({"version":which,"id":d.info()?.id,"rows":stored(&d)?})
    } else {
        Value::Null
    };
    Ok(
        json!({"schema":1,"fsid":hex(&root.fsid()?),"active":active.id,"uuid":hex(&active.uuid),
        "version":version,"alternate":alt,"original":hex(&snapshot.origin),"snapshot":hex(&snapshot.uuid),
        "phase":status["decision"]["phase"].as_str().unwrap_or("normal"),"rows":rows,
        "bytes_checked":rows as u64*4096,"compression":POLICY[version-1],"payload_stored":payload,
        "snapshot_checked":true,"health":health}),
    )
}
fn setup(root: Fd) -> Result<Value> {
    ensure(root.names(2)?.is_empty(), "refuse nonempty seed")?;
    layout(&root)?;
    let v = view(&root)?;
    write_sample(&v, 1)?;
    let (name, snapshot) = v.save(LABEL)?;
    v.set_kept(&name, &hex(&snapshot.uuid), true)?;
    write_sample(&v, 2)?;
    state(&root)
}
fn trial(root: &Fd) -> Result<()> {
    let prior = state(root)?;
    ensure(
        prior["version"] == 2 && matches!(prior["phase"].as_str(), Some("normal" | "returned")),
        "previous trial unresolved",
    )?;
    ensure(root.names(64)?.len() < 48, "lab branch limit reached")?;
    let source = prior["original"]
        .as_str()
        .ok_or_else(|| bad("missing root"))?;
    let snap = prior["snapshot"]
        .as_str()
        .ok_or_else(|| bad("missing checkpoint"))?;
    in_guest(root, &["arm", source, snap])?;
    let s = in_guest(root, &["pre-mount"])?;
    ensure(s["action"] == "try-once", "unexpected branch")?;
    let v = view(root)?;
    verify(&v.data, 1)?;
    write_sample(&v, 3)
}
fn prepare(cmd: &str, root: &Fd) -> Result<Value> {
    if cmd == "trial" {
        trial(root)?;
    }
    let result = state(root)?;
    ensure(
        result["version"] == if cmd == "trial" { 3 } else { 2 },
        "wrong active root",
    )?;
    let v = view(root)?;
    let user = v.data.dir(USER)?;
    update(&user, "ledger", &ledger(RECORDS), true)?;
    ensure(stored(&v.data)? == RECORDS, "commit failed")?;
    update(&user, "ledger", &ledger(RECORDS + 1), false)?;
    ensure(stored(&v.data)? == RECORDS + 1, "second rename not visible")?;
    // Deliberately do not unmount the *process-local* guest. No signal is
    // sent to Android or to any parent process. Process exit drops guest RAM.
    Ok(
        json!({"event":cmd,"phase":result["phase"],"active":result["active"],
        "fsid":result["fsid"],"original":result["original"],"committed":RECORDS,"visible":RECORDS+1}),
    )
}
fn run(root: Fd, args: &[&str]) -> Result<Value> {
    match args {
        ["inspect"] => state(&root),
        [cmd @ ("trial" | "ordinary")] => {
            let observed = prepare(cmd, &root)?;
            println!("{observed}");
            std::io::stdout().flush()?;
            // _exit skips the normal LKL shutdown path and its final flush.
            unsafe { libc::_exit(77) }
        }
        ["recover", fsid, original] => {
            ensure(hex(&root.fsid()?) == *fsid, "unexpected filesystem")?;
            let v = view(&root)?;
            let (_, snap) = check_snapshot(&v)?;
            ensure(
                hex(&snap.origin) == *original && snap.id == 257,
                "unexpected original",
            )?;
            drop(v);
            let previous = in_guest(&root, &["status"])?;
            let selection = in_guest(&root, &["pre-mount"])?;
            let mut now = state(&root)?;
            ensure(
                now["uuid"] == *original && now["version"] == 2,
                "did not recover original",
            )?;
            now["action"] = selection["action"].clone();
            now["before"] = previous["decision"]["phase"]
                .as_str()
                .unwrap_or("normal")
                .into();
            now["interrupted_root"] = previous["active_id"].clone();
            Ok(now)
        }
        _ => Err(invalid("unexpected local operation")),
    }
}
pub(super) fn command(args: &[&str]) -> Result<Value> {
    let base = fs::symlink_metadata(".")?;
    ensure(
        base.is_dir() && base.uid() == unsafe { libc::geteuid() } && base.mode() & 0o077 == 0,
        "expected private lab directory",
    )?;
    let directory = File::open(".")?;
    directory
        .try_lock()
        .map_err(|_| Error::other("another local operation is active"))?;
    let mut report = if args == ["init"] {
        ensure(
            !std::path::Path::new(DISK).try_exists()?,
            "already initialized",
        )?;
        let src = File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(SEED)?;
        owned(&src)?;
        let mut data = Vec::new();
        src.take(sparse::ROOM as u64 + 1).read_to_end(&mut data)?;
        let (raw, resume) = match new_file("new.raw") {
            Ok(f) => {
                sparse::unpack(&data, &f).ctx("seed expansion")?;
                (f, false)
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                // A prior interruption may have left a complete but unpublished
                // disk. Resume only the matching seed. Never overwrite it.
                let f = File::options()
                    .read(true)
                    .write(true)
                    .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                    .open("new.raw")?;
                owned(&f)?;
                let temp = new_file(".identity.raw")?;
                fs::remove_file(".identity.raw")?;
                sparse::unpack(&data, &temp)?;
                let fsid = |file: &File| -> Result<[u8; 16]> {
                    let mut b = [0; 16];
                    file.read_exact_at(&mut b, 65536 + 32)?;
                    Ok(b)
                };
                ensure(fsid(&f)? == fsid(&temp)?, "unrecognized staging disk")?;
                (f, true)
            }
            Err(e) => return Err(e),
        };
        disk(&raw)?;
        let info = lkl::isolated(&raw, |root| {
            if resume && !root.names(64)?.is_empty() {
                state(&root)
            } else {
                setup(root)
            }
        })
        .ctx("initialize guest")?;
        raw.sync_all()?;
        use std::os::fd::AsRawFd;
        let d = directory.as_raw_fd();
        // Publish only after clean unmount. RENAME_NOREPLACE cannot clobber
        // a new destination, and does not require hard links on Android.
        if unsafe {
            libc::syscall(
                libc::SYS_renameat2,
                d,
                c"new.raw".as_ptr(),
                d,
                c"volume.raw".as_ptr(),
                1,
            )
        } != 0
        {
            return Err(Error::last_os_error()).ctx("publish new volume");
        }
        directory.sync_all().ctx("sync publication")?;
        info
    } else {
        ensure(
            matches!(args, ["inspect" | "trial" | "ordinary"] | ["recover", _, _]),
            "unknown local recovery command",
        )?;
        let f = File::options()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(DISK)?;
        disk(&f)?;
        f.try_lock()
            .map_err(|_| Error::other("another writer is using this test disk"))?;
        let mut result = lkl::isolated(&f, |root| run(root, args))?;
        result["allocated_bytes"] = json!(f.metadata()?.blocks() * 512);
        result
    };
    let m = fs::symlink_metadata(DISK)?;
    report["inode"] = json!(m.ino());
    report["disk_bytes"] = json!(m.len());
    report["allocated_bytes"] = json!(m.blocks() * 512);
    report["host_data_replaced"] = json!(false);
    Ok(report)
}
