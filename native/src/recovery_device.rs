// SPDX-License-Identifier: GPL-2.0-only
use crate::{
    lab::{mount, umount},
    recovery::run_at,
    recovery_sample::*,
    sys::*,
    volume::*,
};
use serde_json::{Value, json};
use std::{fs, io::Result};

/// A separate, fixed-name fixture only. The phone's /data stays mounted.
/// Neither a real device selector nor an arbitrary image path is accepted.
pub(super) fn lab_image() -> Result<Value> {
    use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
    const BASE: &str = "/data/local/tmp/canopy-rescue-lab";
    const IMAGE: &str = "/data/local/tmp/canopy-rescue-lab/disk.img";
    const MNT: &str = "/data/local/tmp/canopy-rescue-lab/top";
    const DATA_MNT: &str = "/data/local/tmp/canopy-rescue-lab/probe-data";
    if unsafe { libc::geteuid() } != 0 {
        return err(libc::EPERM);
    }
    crate::lab::check_private(BASE)?;
    ensure(
        fs::read(format!("{BASE}/fixture"))? == b"Canopy recovery trial 1\n",
        "missing fixture identity",
    )?;
    for path in [MNT, DATA_MNT] {
        crate::lab::check_private(path)?;
        ensure(
            fs::read_dir(path)?.next().is_none(),
            "expected empty mount directory",
        )?;
    }
    let disk = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(IMAGE)?;
    let st = disk.metadata()?;
    ensure(
        st.is_file()
            && st.uid() == 0
            && st.mode() & 0o077 == 0
            && st.nlink() == 1
            && st.len() == 512 << 20,
        "expected a 512 MiB private test file",
    )?;
    disk.try_lock().map_err(|_| bad("fixture in use"))?;
    let mut sb = [0u8; 4096];
    disk.read_exact_at(&mut sb, 65536)?;
    ensure(
        &sb[64..72] == b"_BHRfS_M" && &sb[299..310] == b"CANOPY_LAB\0",
        "unexpected lab image label",
    )?;
    crate::lab::private_namespace()?;
    let (dev, path) = crate::lab::loop_device(&disk)?;
    mount(&path, MNT, "btrfs", "subvolid=5,notreelog").ctx("mount fixture top")?;
    let result = (|| {
        let step = |args: &[&str]| run_at(MNT, DATA_MNT, args, |_| {});
        let before = step(&["status"])?;
        let phase = before["decision"]["phase"]
            .as_str()
            .ok_or_else(|| bad("missing recovery record"))?;
        ensure(
            matches!(phase, "switching" | "reverting" | "testing" | "accepted"),
            "wrong test phase",
        )?;
        let initial = Volume::open(Fd::root(MNT)?, None, true)?;
        let (key, saved) = check_snapshot(&initial)?;
        ensure(
            saved.id == 257
                && before["snapshots"][0]["label"] == "recovery-baseline"
                && before["decision"]["snapshot"] == hex(&saved.uuid)
                && initial.snapshot(&key)?.1.read_only,
            "unknown fixture checkpoint",
        )?;
        drop(initial);
        let after = step(&["pre-mount"])?;
        let repeated = step(&["pre-mount"])?;
        let accepted = phase == "accepted";
        let expected = if accepted { 3 } else { 2 };
        ensure(
            after["active_id"] == if accepted { 263 } else { 256 }
                && after["active_id"] == repeated["active_id"]
                && after["action"] == if accepted { "accepted" } else { "auto-return" },
            "wrong root after recovery",
        )?;
        mount(&path, DATA_MNT, "btrfs", "subvol=@userdata,notreelog")?;
        {
            let selected = Fd::root(DATA_MNT)?;
            ensure(
                after["active_uuid"] == hex(&selected.info()?.uuid),
                "mount disagrees with selection",
            )?;
            verify(&selected, expected)?;
            ensure(
                step(&["pre-mount"]).is_err(),
                "active volume was not blocked",
            )?;
        }
        umount(DATA_MNT)?;
        let v = Volume::open(Fd::root(MNT)?, None, true)?;
        check_snapshot(&v)?;
        let spare = v.top.dir(
            after["alternate_name"]
                .as_str()
                .ok_or_else(|| bad("missing alternate"))?,
        )?;
        let other = if accepted {
            2
        } else if verify(&spare, 1).is_ok() {
            1
        } else {
            3
        };
        verify(&spare, other)?;
        let health = v.data.health()?;
        ensure(
            health["deviceErrors"]["corruption"] == 0
                && health["deviceErrors"]["write"] == 0
                && health["deviceErrors"]["read"] == 0,
            "fixture I/O errors",
        )?;
        v.top.sync_fs()?;
        Ok(
            json!({"kernel":fs::read_to_string("/proc/sys/kernel/osrelease")?.trim(),
            "phase_before":phase,"phase_after":after["decision"]["phase"],
            "active_before":before["active_id"],"active_after":after["active_id"],
            "active_version":expected,"alternate_version":other,"snapshot_version":1,
            "same_after_retry":true,"read_only_checkpoint":true,"mount_guard":true,
            "data_path":"private test mount","isolated_loop":true}),
        )
    })();
    let _ = umount(DATA_MNT);
    umount(MNT)?;
    drop(dev);
    disk.sync_all()?;
    result
}
