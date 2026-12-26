// SPDX-License-Identifier: GPL-2.0-only
//! The same record and commit format for native UFS operation and app recovery.
use crate::{sys::*, volume::hex};
use serde_json::{Value, json};
use std::io::{Read, Result, Write};
pub const RECORDS: u32 = 256;
pub(crate) fn ledger(count: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(count as usize * 4096);
    for i in 1..=count {
        let row = format!("Canopy ledger / {i:08} / {count:08}\n");
        out.extend_from_slice(&row.as_bytes().repeat(160)[..4096]);
    }
    out
}
pub(crate) fn stored(dir: &Fd) -> Result<u32> {
    let mut data = Vec::new();
    dir.dir("user")?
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
pub(crate) fn update(dir: &Fd, name: &str, data: &[u8], sync: bool) -> Result<()> {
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

fn marker(dir: &Fd, boot: u32) -> Result<Vec<u8>> {
    let info = dir.info()?;
    Ok(format!(
        "Canopy UFS check v1 / {} / {} / {} / {}\n",
        boot,
        hex(&dir.fsid()?),
        info.id,
        hex(&info.uuid)
    )
    .as_bytes()
    .repeat(160))
}
#[cfg(all(target_os = "android", feature = "ufs-lab", not(feature = "lkl")))]
pub(crate) fn mark(dir: &Fd, boot: u32) -> Result<()> {
    update(
        &dir.dir("user")?,
        "ufs-committed",
        &marker(dir, boot)?,
        true,
    )
}
pub(crate) fn witness(dir: &Fd) -> Result<Value> {
    let mut data = Vec::new();
    let f = match dir.dir("user")?.reader("ufs-committed") {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Value::Null),
        other => other?,
    };
    f.take(32769).read_to_end(&mut data)?;
    let boot = std::str::from_utf8(&data)
        .ok()
        .and_then(|s| s.split(" / ").nth(1))
        .and_then(|s| s.parse::<u32>().ok())
        .ok_or_else(|| bad("malformed UFS proof"))?;
    if boot == 0 || data != marker(dir, boot)? {
        return Err(bad("UFS proof does not match the selected root"));
    }
    Ok(json!({"boot_count":boot,"bytes":data.len(),"verified":true}))
}
