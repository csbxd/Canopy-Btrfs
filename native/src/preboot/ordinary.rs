// SPDX-License-Identifier: GPL-2.0-only
//! A non-trial interruption. Commit a full 256-record file, then publish a
//! replacement without fsync. The controller must not select an old snapshot
//! just because a previous boot stopped with dirty pages.
use super::trial::{action, healthy, mount_active, stop};
use super::*;
use crate::{
    live::manage,
    recovery_sample::{change_version, check_snapshot, verify},
    sys::Fd,
    volume::{Volume, hex, layout},
};
use std::io::Write;

fn rows(count: u32) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(4096 * count as usize);
    for i in 1..=count {
        let record = format!("Canopy ledger / {i:08} / {count:08}\n");
        let page = record.as_bytes().repeat(160);
        bytes.extend_from_slice(&page[..4096]);
    }
    bytes
}
fn read(dir: &Fd) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    dir.reader("ledger")?
        .take(257 * 4096 + 1)
        .read_to_end(&mut buf)?;
    Ok(buf)
}
fn publish(dir: &Fd, count: u32, sync: bool) -> Result<()> {
    let data = rows(count);
    let mut file = dir.create("new-ledger")?;
    file.write_all(&data)?;
    if sync {
        file.sync_file()?;
    }
    drop(file);
    dir.rename("new-ledger", "ledger", 0)?;
    if sync {
        dir.sync_file()?;
    }
    ensure(read(dir)? == data, "ledger did not become visible")
}

pub(super) fn dirty() -> Result<()> {
    let top = Fd::root(TOP)?;
    ensure(
        top.names(2)?.is_empty(),
        "ordinary test needs a new fixture",
    )?;
    layout(&top)?;
    let chosen = action(&["pre-mount"])?;
    ensure(
        chosen["action"] == "no-trial",
        "unexpected recovery decision",
    )?;
    let data = mount_active(&chosen, 0)?;
    change_version(1)?;
    let v = Volume::open(top, Some(Fd::root("/data")?), true)?;
    let (name, snap) = v.save("ordinary-checkpoint")?;
    v.set_kept(&name, &hex(&snap.uuid), true)?;
    change_version(2)?;
    check_snapshot(&v)?;
    verify(&data, 2)?;
    let user = data.dir("user")?;
    publish(&user, 256, true)?;
    publish(&user, 257, false)?;
    stop("renamed-without-fsync")
}
pub(super) fn observed() -> Result<Value> {
    let v = Volume::open(Fd::root(TOP)?, Some(Fd::root("/data")?), true)?;
    let state = manage(&["status"])?.ok_or_else(|| bad("missing mounted status"))?;
    ensure(
        state["snapshots"][0]["label"] == "ordinary-checkpoint"
            && read(&v.data.dir("user")?)? == rows(257),
        "dirty version not visible on live root",
    )?;
    Ok(
        json!({"fsid":hex(&v.top.fsid()?),"active_uuid":hex(&v.data.info()?.uuid),
        "active_id":v.data.info()?.id,"committed_rows":256,"visible_rows":257,
        "committed_bytes":256*4096,"file_and_directory_fsync":true,"second_rename_synced":false}),
    )
}
pub(super) fn reopen() -> Result<Value> {
    let status = action(&["status"])?;
    ensure(status.get("decision").is_none(), "unexpected trial journal")?;
    let chosen = action(&["pre-mount"])?;
    ensure(
        chosen["action"] == "no-trial",
        "unrequested snapshot recovery",
    )?;
    let data = mount_active(&chosen, 2)?;
    let v = Volume::open(Fd::root(TOP)?, Some(Fd::root("/data")?), true)?;
    let (_, snapshot) = check_snapshot(&v)?;
    let health = healthy(&v)?;
    let bytes = read(&data.dir("user")?)?;
    let count = if bytes == rows(256) {
        256
    } else if bytes == rows(257) {
        257
    } else {
        return Err(bad("ledger incomplete or missing committed records"));
    };
    let id = data.info()?;
    ensure(
        id.uuid == snapshot.origin,
        "old root selected without a request",
    )?;
    let s = json!({"phase":"no-trial","fsid":hex(&v.top.fsid()?),"active_id":id.id,"active_uuid":hex(&id.uuid),
        "active_version":2,"snapshot_id":snapshot.id,"snapshot_verified":true,"health":health});
    drop(v);
    drop(data);
    umount("/data")?;
    Ok(
        json!({"action":"no-trial","before":s,"after":s,"mounted":"/data","subvolume":"@userdata",
        "verified_version":2,"active_id":id.id,"mount_guard":true,"fresh_process_retry":true,"verified_mount":true,"interrupted":false,
        "committed_rows":256,"recovered_rows":count,"all_rows_compared":true,
        "unsynced_replacement_lost":count==256}),
    )
}
#[test]
fn fixture_dimensions() {
    let original = rows(256);
    let next = rows(257);
    assert_eq!(original.len(), 1 << 20);
    assert_eq!(next.len(), (1 << 20) + 4096);
    assert!(
        original
            .as_chunks::<4096>()
            .0
            .iter()
            .zip(next.as_chunks::<4096>().0.iter())
            .all(|(a, b)| a != b)
    );
}
