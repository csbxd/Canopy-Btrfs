// SPDX-License-Identifier: GPL-2.0-only
//! Deterministic test data shared by the isolated recovery fixtures.
use crate::{btrfs::Info, sys::*, volume::*};
use std::io::{Read, Result};
pub(crate) const POLICY: [&str; 3] = ["zstd", "lzo", "zlib"];
pub(crate) const ROLES: [&str; 3] = ["system", "media", "user"];

pub(crate) fn ensure(valid: bool, msg: &'static str) -> Result<()> {
    if valid { Ok(()) } else { Err(bad(msg)) }
}

pub(crate) fn bytes(version: usize) -> Vec<u8> {
    format!("Canopy userdata trial #{version:02}\n")
        .as_bytes()
        .repeat(32768)
}

pub(crate) fn verify(dir: &Fd, version: usize) -> Result<u64> {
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

pub(crate) fn check_snapshot(v: &Volume) -> Result<(String, Info)> {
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

#[cfg(any(
    all(feature = "guest", not(feature = "lkl")),
    all(target_os = "linux", feature = "preboot-lab", not(feature = "lkl")),
    all(target_os = "android", feature = "ufs-lab", not(feature = "lkl"))
))]
mod writer {
    use super::*;
    use crate::live::manage;
    use std::io::Write;
    pub(crate) fn store(dir: &Fd, name: &str, bytes: &[u8]) -> Result<()> {
        let mut file = dir.create(name)?;
        file.write_all(bytes)?;
        file.sync_file()
    }
    pub(crate) fn change_version(version: usize) -> Result<()> {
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
}
#[cfg(any(
    all(feature = "guest", not(feature = "lkl")),
    all(target_os = "linux", feature = "preboot-lab", not(feature = "lkl")),
    all(target_os = "android", feature = "ufs-lab", not(feature = "lkl"))
))]
pub(crate) use writer::change_version;
#[cfg(all(feature = "guest", not(feature = "lkl")))]
pub(crate) use writer::store;
