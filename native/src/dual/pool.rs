// SPDX-License-Identifier: GPL-2.0-only
//! Mount only a verified sibling. This code has no loop or F2FS image path.
use super::*;
use crate::{
    lab,
    sys::{Fd, put64, u64at},
    volume::{self, Volume},
};
use canopy::split::GIB;
use std::{io::Write, os::unix::fs::OpenOptionsExt};

pub const MNT: &str = "/data/adb/canopy-dual/mnt";
const PROOF: &str = "/data/adb/canopy-dual/mnt/.canopy-integrity";
const MKFS: &str = "/data/adb/canopy-dual/install";

pub fn uuid(s: &str) -> Result<[u8; 16]> {
    let mut bytes = [0; 16];
    require(
        s.len() == 36
            && s.is_ascii()
            && s.bytes().enumerate().all(|(i, x)| {
                if [8, 13, 18, 23].contains(&i) {
                    x == b'-'
                } else {
                    x.is_ascii_hexdigit()
                }
            }),
        "invalid volume id",
    )?;
    let short = s.replace('-', "");
    for (i, v) in bytes.iter_mut().enumerate() {
        *v = u8::from_str_radix(&short[2 * i..2 * i + 2], 16).map_err(|_| bad("invalid UUID"))?;
    }
    require(bytes != [0; 16], "zero volume id")?;
    Ok(bytes)
}

pub(super) fn super_size(dev: &File, id: [u8; 16]) -> Result<Option<u64>> {
    let mut b = [0u8; 4096];
    dev.read_exact_at(&mut b, 65536)?;
    if &b[64..72] != b"_BHRfS_M" {
        return Ok(None);
    }
    require(
        b[32..48] == id && u64at(&b, 48) == 65536 && u64at(&b, 136) == 1,
        "foreign or multi-device Btrfs",
    )?;
    Ok(Some(u64at(&b, 112)))
}

fn initialize(path: &str, txn: &mut Value) -> Result<()> {
    require(
        txn["phase"] == "published" && txn["seq"] == 1 && txn["old"] == 0 && txn["target"] == 256,
        "format not armed",
    )?;
    let (boundary, complete) = pool_map::inspect()?;
    require(
        complete && boundary == Boundary::first(),
        "not initial capacity",
    )?;
    let s = txn["uuid"]
        .as_str()
        .ok_or_else(|| bad("missing initial id"))?
        .to_owned();
    uuid(&s)?;
    let pin = text(&format!("{BASE}/provision-id"))?;
    require(pin == s, "one-time id mismatch")?;
    lab::check_private(MKFS)?;
    for file in ["mkfs.btrfs", "ld.so"] {
        let m = fs::symlink_metadata(format!("{MKFS}/{file}"))?;
        require(
            m.is_file() && m.uid() == 0 && m.mode() & 0o022 == 0,
            "untrusted local mkfs",
        )?;
    }
    // A failed or interrupted initial format must never trigger a second
    // automatic format. Only matching, mountable existing media can continue.
    txn["phase"] = json!("creating");
    save(TXN, txn)?;
    let result = Command::new(format!("{MKFS}/ld.so"))
        .env_clear()
        .args([
            "--library-path",
            MKFS,
            &format!("{MKFS}/mkfs.btrfs"),
            "--nodiscard",
            "-s",
            "4096",
            "-n",
            "16384",
            "-d",
            "single",
            "-m",
            "single",
            "-O",
            "^block-group-tree,free-space-tree,no-holes",
            "-L",
            "CANOPY_UFS",
            "-U",
            &s,
            path,
        ])
        .output()?;
    if !result.status.success() {
        let mut message = String::from_utf8_lossy(&result.stderr).to_string();
        message.truncate(
            message
                .char_indices()
                .nth(360)
                .map_or(message.len(), |x| x.0),
        );
        return Err(io::Error::other(format!("initial mkfs stopped: {message}")));
    }
    Ok(())
}

fn capacity(top: &Fd) -> Result<u64> {
    let mut b = [0u8; 4096];
    put64(&mut b, 0, 1);
    unsafe { top.ioctl(0xd000941e, &mut b) }?;
    Ok(u64at(&b, 32))
}
pub fn resize(top: &Fd, n: u32) -> Result<()> {
    let arg = format!("{n}G");
    let mut b = [0u8; 4096];
    b[8..8 + arg.len()].copy_from_slice(arg.as_bytes());
    // SAFETY: BTRFS_IOC_RESIZE, one bounded positive absolute GiB size.
    unsafe { top.ioctl(0x50009403, &mut b) }?;
    top.sync_fs()?;
    require(
        capacity(top)? == u64::from(n) * GIB,
        "unexpected resized Btrfs device capacity",
    )
}
fn prove(top: &Fd, first: bool) -> Result<()> {
    let mut expected = Vec::with_capacity(1 << 20);
    for n in 0..256u32 {
        expected.extend_from_slice(&n.to_le_bytes().repeat(1024));
    }
    if first && !Path::new(PROOF).try_exists()? {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(PROOF)?;
        file.write_all(&expected)?;
        file.sync_all()?;
        top.sync_fs()?;
    }
    let m = fs::symlink_metadata(PROOF)?;
    require(
        m.is_file() && m.nlink() == 1 && m.len() == 1 << 20 && fs::read(PROOF)? == expected,
        "volume continuity record mismatch",
    )
}

pub fn mounted<T>(
    txn: &mut Value,
    initializing: bool,
    operation: impl FnOnce(Volume) -> Result<T>,
) -> Result<T> {
    let id = uuid(
        txn["uuid"]
            .as_str()
            .ok_or_else(|| bad("missing identity"))?,
    )?;
    let (boundary, complete) = pool_map::inspect()?;
    require(complete, "degraded boundary records")?;
    let n = boundary.active;
    let target = u64::from(n) * GIB;
    let first = initializing && boundary.sequence == 1 && txn["old"] == 0;
    lab::check_private(MNT)?;
    require(
        fs::read_dir(MNT)?.next().is_none(),
        "occupied management path",
    )?;
    let mut dm = pool_map::Mapping::open(false)?;
    let mut size = super_size(&File::open(dm.path())?, id)?;
    if size.is_none() && first {
        initialize(dm.path(), txn)?;
        size = super_size(&File::open(dm.path())?, id)?;
    }
    let old = u64::from(boundary.previous) * GIB;
    require(
        size == Some(target) || (initializing && old > 0 && old < target && size == Some(old)),
        "unrecognized Btrfs size, refusing to mount",
    )?;
    lab::mount(
        dm.path(),
        MNT,
        "btrfs",
        "subvolid=5,ssd,compress=zstd:3,nodiscard",
    )?;
    let r = (|| {
        let top = Fd::root(MNT)?;
        require(top.fsid()? == id, "mounted Btrfs identity mismatch")?;
        if first {
            volume::layout(&top)?;
        }
        let v = Volume::open(top, None, false)?;
        prove(&v.top, first)?;
        if capacity(&v.top)? != target {
            require(
                initializing && !first && old < target && capacity(&v.top)? == old,
                "unmatched receiver",
            )?;
            resize(&v.top, n)?;
        }
        v.cleanup_private()?;
        operation(v)
    })();
    lab::umount(MNT)?;
    dm.close()?;
    r
}
