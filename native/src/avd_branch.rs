// SPDX-License-Identifier: GPL-2.0-only
//! Only built for an isolated SDK guest. It neither mounts a filesystem nor
//! replaces a live root. The selected default is observed on the next cold boot.
use crate::{btrfs::*, sys::*, volume::Volume};
use serde_json::{Value, json};
use std::{fs, io::Result, path::Path};

const CANDIDATE: &str = "@canopy-trial";
const DEFAULT_SUBVOL: u32 = 0x4008_9413;
const OLD: &[u8] = b"canopy-android-test-one";
const NEW: &[u8] = b"canopy-android-test-two";
const TRIAL: &[u8] = b"canopy-android-test-three";

fn check_marker(dir: &Fd, version: &[u8]) -> Result<()> {
    let file = dir.dir("local")?.dir("tmp")?.reader("canopy-state")?;
    if file.stat()?.size != version.len() as u64 {
        return Err(bad("wrong version length"));
    }
    let mut bytes = [0u8; 32];
    use std::io::Read;
    let mut file = file;
    file.read_exact(&mut bytes[..version.len()])?;
    if &bytes[..version.len()] != version {
        return Err(bad("wrong marker on an Android test branch"));
    }
    Ok(())
}

fn sdk_only() -> Result<()> {
    let boot = fs::read_to_string("/proc/bootconfig")?;
    let os = fs::read_to_string("/proc/sys/kernel/osrelease")?;
    let mapper = fs::canonicalize("/dev/block/mapper/userdata")?;
    let name = mapper
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| bad("missing virtual mapping"))?;
    if !crate::virtual_kernel::supported(&os)
        || !boot.contains("CANOPYEMU")
        || !boot.contains("Canopy-Test")
        || !name.starts_with("dm-")
        || !Path::new("/sys/class/block")
            .join(name)
            .join("slaves/vdc")
            .is_dir()
        || fs::read_to_string("/sys/class/block/vdc/size")?.trim() != "4194304"
        || fs::read("/mnt/canopy/virtual-branch")? != b"Canopy disposable AVD 36\n"
    {
        return err(libc::EPERM);
    }
    Ok(())
}

pub fn check(stage: &str) -> Result<Value> {
    sdk_only()?;
    let live = Fd::root("/data")?;
    let top = Fd::root("/mnt/canopy")?;
    let active = live.info()?;
    if active.read_only || live.fsid()? != top.fsid()? {
        return err(libc::EXDEV);
    }
    let v = Volume::open(top, None, true)?;
    let original = v.data.info()?;
    let names = v.history.names(2)?;
    let [name] = names.as_slice() else {
        return Err(bad("expected only one test snapshot"));
    };
    let (snapshot, saved) = v.snapshot(name)?;
    if saved.origin != original.uuid || !saved.read_only {
        return err(libc::ESTALE);
    }
    check_marker(&snapshot, OLD)?;
    check_marker(&v.data, NEW)?;
    let one_shot = Path::new("/mnt/canopy/oneshot").exists();
    if stage == "retry" && !one_shot {
        return err(libc::EPERM);
    }
    if matches!(stage, "prepare" | "retry") {
        if active.uuid != original.uuid {
            return err(libc::EXDEV);
        }
        if stage == "retry" {
            let abandoned = v.top.dir(CANDIDATE)?;
            let prior = abandoned.info()?;
            if prior.origin != saved.uuid
                || prior.read_only
                || prior.id == original.id
                || prior.parent != TOP
                || prior.name != CANDIDATE
                || abandoned.fsid()? != v.top.fsid()?
            {
                return err(libc::ESTALE);
            }
            check_marker(&abandoned, OLD)?;
            // Do not reuse or discard the volume whose boot was interrupted.
            drop(abandoned);
            v.top.rename(CANDIDATE, "@failed-boot", 1)?;
            v.top.sync_fs()?;
        }
        v.top.make_subvolume(CANDIDATE, Some(&snapshot), false)?;
    }
    let branch = v.top.dir(CANDIDATE)?;
    let info = branch.info()?;
    if info.read_only
        || info.parent != TOP
        || info.name != CANDIDATE
        || info.origin != saved.uuid
        || branch.fsid()? != v.top.fsid()?
        || info.id == original.id
    {
        return err(libc::ESTALE);
    }
    check_marker(
        &branch,
        if matches!(stage, "prepare" | "retry") {
            OLD
        } else {
            TRIAL
        },
    )?;
    if one_shot && stage != "prepare" {
        let kept = v.top.dir("@failed-boot")?;
        let prior = kept.info()?;
        if prior.origin != saved.uuid
            || prior.id == info.id
            || prior.id == original.id
            || prior.read_only
        {
            return err(libc::ESTALE);
        }
        check_marker(&kept, OLD)?;
    }
    let (expected, next) = match stage {
        "prepare" | "retry" => (&original, Some(&info)),
        "return" => (&info, Some(&original)),
        "verify" => (&original, None),
        _ => return Err(invalid("unknown virtual test stage")),
    };
    if active.uuid != expected.uuid || active.id != expected.id {
        return err(libc::EXDEV);
    }
    if let Some(next) = next
        && !one_shot
    {
        live.sync_fs()?;
        // SAFETY: the DEFAULT_SUBVOL UAPI takes a pointer to one u64.
        // Only IDs obtained from the checked synthetic tree reach this ioctl.
        unsafe { v.top.ioctl(DEFAULT_SUBVOL, &mut next.id.to_ne_bytes()) }?;
        v.top.sync_fs()?;
        if live.info()?.uuid != active.uuid {
            return Err(bad("running mount changed"));
        }
    }
    let mut record = json!({"stage":stage,"active_id":active.id,"source_id":original.id,
        "snapshot_id":saved.id,"clone_id":info.id,"next_id":next.map(|n|n.id),
        "snapshot_read_only":true,"parent_uuids_verified":true,"versions_checked":true});
    if one_shot {
        record["default_subvolume_modified"] = json!(false);
        record["retained_failed_boot"] = json!(stage != "prepare");
    }
    Ok(record)
}
