// SPDX-License-Identifier: GPL-2.0-only
//! Emulate a bootloader's one-use request on the host. The read-only SDK
//! product contains both fixed fstab variants. No on-disk default changes.
use super::*;

const NORMAL: &str = "androidboot.fstab_suffix = \"ranchu\"";
const TRIAL: &str = "androidboot.fstab_suffix = \"canopytrial\"";
const TICKET: &str = "trial-once";

pub fn enabled() -> bool {
    Path::new("oneshot.enabled").is_file()
}

pub fn prepare(cfg: &str) -> Result<()> {
    require(
        cfg.matches(NORMAL).count() == 1,
        "expected one fstab selector",
    )?;
    let alternate = cfg.replace(NORMAL, TRIAL);
    fs::write("trial.initrd", bootconfig(fs::read("ramdisk")?, &alternate))?;
    mkdir("selector")
}

fn arm(dir: &Path, id: u64) -> Result<()> {
    require(matches!(id, 258 | 259), "unexpected trial id")?;
    let mut file = fs::File::create_new(dir.join("next"))?;
    file.write_all(&id.to_le_bytes())?;
    file.sync_all()?;
    // Never replace a pending request. Incomplete staging is not a request.
    fs::hard_link(dir.join("next"), dir.join(TICKET))?;
    fs::remove_file(dir.join("next"))?;
    fs::File::open(dir)?.sync_all()
}

fn consume(dir: &Path) -> Result<Option<u64>> {
    let request = dir.join(TICKET);
    let raw = match fs::read(&request) {
        Ok(data) => data,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let id = u64::from_le_bytes(
        raw.try_into()
            .map_err(|_| io::Error::other("malformed trial request"))?,
    );
    require(matches!(id, 258 | 259), "unexpected trial id")?;
    // Spend the trial *before* attempting to start Android. If QEMU dies
    // before init, no callback from the failed guest is necessary.
    fs::remove_file(request)?;
    fs::File::open(dir)?.sync_all()?;
    Ok(Some(id))
}
pub fn select_image(name: &str) -> Result<&'static str> {
    let selected = consume(Path::new("selector"))?;
    let initrd = if selected.is_some() {
        "trial.initrd"
    } else {
        "test.initrd"
    };
    require(
        selected
            == match name {
                "early" => Some(258),
                "trial" => Some(259),
                _ => None,
            },
        "one-shot selection out of sequence",
    )?;
    Ok(initrd)
}
pub fn check_mount(s: &mut UnixStream, stage: &str, options: &str) -> Result<()> {
    let (expected, suffix, path) = match stage {
        "early" => (258, "canopytrial", "subvol=/@canopy-trial"),
        "trial" => (259, "canopytrial", "subvol=/@canopy-trial"),
        _ => (256, "ranchu", "subvol=/@userdata"),
    };
    require(
        guest(s, "getprop ro.boot.fstab_suffix")? == suffix
            && options.split(',').any(|x| x == path)
            && options
                .split(',')
                .any(|x| x == format!("subvolid={expected}")),
        &format!("unexpected boot root during {stage}: {options}"),
    )
}
pub fn early(s: &mut UnixStream, options: &str) -> Result<Value> {
    require(
        guest(s, "getprop sys.boot_completed")? != "1",
        "missed early interruption",
    )?;
    Ok(
        json!({"name":"early","kernel":guest(s,"uname -r")?,"mount_options":options,"fs":"btrfs",
      "init_user0":true,"boot_completed_observed":false,"before_sha256":FIRST}),
    )
}
pub fn cut(mut vm: Vm, name: &str, mut row: Value) -> Result<Value> {
    use std::os::unix::process::ExitStatusExt;
    require(
        enabled()
            && matches!(name, "early" | "trial")
            && row["fs"] == "btrfs"
            && !Path::new("selector/trial-once").exists(),
        "expected a consumed one-shot request",
    )?;
    vm.0.kill()?;
    let status = vm.0.wait()?;
    let text = log(name)?;
    require(
        status.signal() == Some(9)
            && has_init(&text)
            && healthy_kernel(&text)
            && !text.contains("reboot: Power down")
            && !text.contains(":/data opts rw,"),
        "unclean trial or unexpected termination",
    )?;
    row["clean_shutdown"] = json!(false);
    row["qemu_sigkill"] = json!(true);
    row["ticket_consumed_before_boot"] = json!(true);
    fs::write(
        format!("{name}/result.json"),
        serde_json::to_string_pretty(&row)?,
    )?;
    Ok(row)
}

fn request(boot: &Value) -> Result<()> {
    let item = &boot["native_btrfs"]["selection"];
    require(
        boot["clean_shutdown"] == true
            && item["default_subvolume_modified"] == false
            && item["parent_uuids_verified"] == true
            && item["versions_checked"] == true
            && item["source_id"] == 256
            && item["snapshot_id"] == 257
            && item["next_id"] == item["clone_id"],
        "unverified trial candidate",
    )?;
    arm(
        Path::new("selector"),
        item["clone_id"].as_u64().unwrap_or(0),
    )
}

pub fn exercise() -> Result<Value> {
    let disk = "active/userdata.raw";
    let first = stage("first", disk, "btrfs", None, Some("one"))?;
    let update = stage("update", disk, "btrfs", Some(FIRST), Some("two"))?;
    let prepared = stage("prepare", disk, "btrfs", Some(SECOND), None)?;
    request(&prepared)?;
    let early = stage("early", disk, "btrfs", Some(FIRST), None)?;
    let retry = stage("retry", disk, "btrfs", Some(SECOND), None)?;
    request(&retry)?;
    let trial = stage("trial", disk, "btrfs", Some(FIRST), Some("three"))?;
    let verify = stage("verify", disk, "btrfs", Some(SECOND), None)?;
    let five = [&first, &update, &retry, &trial, &verify];
    // There are two consequent boots of the original in the middle. Check
    // both joins separately. Its image can advance even on a read-only UI.
    let get = |boot: &Value, field: &str| {
        boot["native_btrfs"]["app"][field]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };
    for (prior, next) in [
        (&first, &update),
        (&update, &prepared),
        (&prepared, &retry),
        (&first, &trial),
        (&retry, &verify),
    ] {
        let digest = get(prior, "private_after_sha256");
        require(
            digest.len() == 64 && digest == get(next, "private_before_sha256"),
            "app state mismatch after an interrupted trial",
        )?;
    }
    wal::verify(five)?;
    require(
        prepared["native_btrfs"]["snapshot_wal_sha256"] == first["wal"]["wal_sha256"]
            && verify["native_btrfs"]["selection"]["retained_failed_boot"] == true,
        "missing previous snapshot or interrupted clone",
    )?;
    Ok(
        json!({"virtual_device":true,"hardware_wrapped_key_tested":false,"sdk_archive_sha256":SDK,
        "disk_files":1,"host_snapshot":false,"metadata_in_snapshot":false,
        "physical_power_loss_tested":false,"selection_location":"host bootloader model",
        "btrfs_default_modified":false,"one_shot_launches":2,"return_to_original":2,
        "runs":[first,update,prepared,early,retry,trial,verify]}),
    )
}

#[test]
fn trial_is_single_use_even_if_the_guest_never_reports_back() {
    let dir = PathBuf::from(run("mktemp", &["-d"]).unwrap());
    assert_eq!(consume(&dir).unwrap(), None);
    assert!(arm(&dir, 256).is_err());
    arm(&dir, 258).unwrap();
    assert_eq!(consume(&dir).unwrap(), Some(258));
    assert_eq!(consume(&dir).unwrap(), None);
    fs::write(dir.join("next"), b"partial").unwrap();
    assert_eq!(consume(&dir).unwrap(), None);
    fs::remove_file(dir.join("next")).unwrap();
    fs::remove_dir(dir).unwrap();
}
