// SPDX-License-Identifier: GPL-2.0-only
//! Additional destructive fault on a *new copy* of this invocation's own
//! synthetic output. No caller-supplied image, block node or mount operation.
use super::*;
use std::os::unix::fs::{FileExt, MetadataExt};

fn validate(image: &str, mirror: &str) -> Result<bool> {
    let check = Command::new("btrfs")
        .env("LC_ALL", "C")
        .args(["check", "--readonly", "--super", mirror, image])
        .output()?;
    let mut bytes = check.stdout;
    bytes.extend(check.stderr);
    fs::write(format!("{image}-{mirror}.txt"), &bytes)?;
    Ok(check.status.success() && String::from_utf8_lossy(&bytes).contains("no error found"))
}

fn test_copy(kernel: &Kernel) -> Result<Value> {
    let untouched = Path::new("../13-fault.img");
    let info = untouched.symlink_metadata()?;
    need(
        info.file_type().is_file() && info.len() == 512 << 20 && info.nlink() == 1,
        "invalid fixture disk",
    )?;
    let source = hash(untouched)?;
    fs::copy("../test.gz", "test.gz")?;
    let image = "damaged.img";
    let mut fresh = fs::File::create_new(image)?;
    std::io::copy(&mut fs::File::open(untouched)?, &mut fresh)?;
    let mut block = [0u8; 4096];
    fresh.read_exact_at(&mut block, 65536)?;
    need(
        &block[64..72] == b"_BHRfS_M" && &block[299..310] == b"CANOPY_LAB\0",
        "not the lab volume produced in this run",
    )?;
    fresh.write_all_at(&[0; 4096], 65536)?;
    fresh.sync_all()?;
    drop(fresh);
    let fault_digest = hash(Path::new(image))?;
    need(
        source != fault_digest && !validate(image, "0")? && validate(image, "1")?,
        "expected a missing primary and a valid second superblock",
    )?;
    let mut results = Vec::new();
    for (id, version) in [(256, 2), (257, 1), (263, 3)] {
        let destination = format!("root-{id}");
        fs::create_dir(&destination)?;
        let restore = Command::new("btrfs")
            .args([
                "restore",
                "-u",
                "1",
                "-r",
                &id.to_string(),
                image,
                &destination,
            ])
            .output()?;
        need(restore.status.success(), "read-only extraction failed")?;
        let root = Path::new(&destination);
        for role in ["system", "user", "media"] {
            need(
                fs::read(root.join(role).join("state"))? == format!("{role}/{version}").as_bytes(),
                "restored role marker mismatch",
            )?;
        }
        let payload = format!("Canopy userdata trial #{version:02}\n")
            .as_bytes()
            .repeat(32768);
        need(
            fs::read(root.join("payload"))? == payload,
            "restored data mismatch",
        )?;
        results.push(
            json!({"id":id,"version":version,"checked_bytes":payload.len(),"roles_verified":3}),
        );
    }
    need(
        hash(Path::new(image))? == fault_digest,
        "extraction modified input",
    )?;
    let mut repair = fs::File::create_new("userdata.img")?;
    std::io::copy(&mut fs::File::open(image)?, &mut repair)?;
    repair.sync_all()?;
    drop(repair);
    let fixed = Command::new("btrfs")
        .env("LC_ALL", "C")
        .args(["rescue", "super-recover", "-y", "userdata.img"])
        .output()?;
    // btrfs-progs 7.3 returns 2 for a corrected copy. Independently verify
    // both mirrors and boot the repaired copy instead of trusting the code.
    need(
        matches!(fixed.status.code(), Some(0 | 2))
            && validate("userdata.img", "0")?
            && validate("userdata.img", "1")?,
        "secondary working copy not verified",
    )?;
    let selected = boot(0, kernel, OFFLINE[14])?;
    need(
        selected["phase"] == "accepted"
            && selected["verified_version"] == 3
            && selected["active_id"] == 263
            && selected["verified_snapshot_version"] == 1,
        "unexpected boot from the second working copy",
    )?;
    need(
        hash(untouched)? == source && hash(Path::new(image))? == fault_digest,
        "one of the inputs changed",
    )?;
    Ok(
        json!({"fixture_only":true,"blanked_offset":65536,"blanked_bytes":4096,
        "source_unchanged":true,"damaged_input_unchanged":true,"primary_available":false,
        "secondary_check_passed":true,"extracted":results,"repair_on_third_file_only":true,
        "super_recover_exit":fixed.status.code(),"both_copies_checked_after_repair":true,
        "boot":selected}),
    )
}
pub(super) fn exercise(kernel: &Kernel) -> Result<()> {
    let start = env::current_dir()?;
    fs::DirBuilder::new().mode(0o700).create("mirror")?;
    env::set_current_dir("mirror")?;
    let result = test_copy(kernel);
    env::set_current_dir(start)?;
    fs::write(
        "mirror.json",
        serde_json::to_string_pretty(&result?)? + "\n",
    )?;
    eprintln!("Recovered all three versions and verified the separate repaired copy");
    Ok(())
}
