// SPDX-License-Identifier: GPL-2.0-only
//! A fixed order of three ARM64 test products, one disk pair. This is a
//! compatibility check on fresh SDK images, with no hardware or OTA.
use super::*;
const RELEASES: [&str; 3] = [
    "6.6.165-4k-canopy-lab-genksyms-android",
    "6.12.122-4k-canopy-lab-dwarf-android",
    "6.18.39-4k-canopy-lab-dwarf-android",
];

pub fn targets(args: &mut Vec<std::ffi::OsString>) -> Result<Vec<PathBuf>> {
    require(
        args.len() == 8 && args[0] == "branch",
        "--roundtrip branch SDK.zip NEW_DIRECTORY KERNEL_66 APK METER KERNEL_612 KERNEL_618",
    )?;
    let mut extra = vec![];
    for (index, expected) in [3, 6, 7].into_iter().zip(RELEASES) {
        let directory = Path::new(&args[index]).canonicalize()?;
        let release = fs::read_to_string(directory.join("include/config/kernel.release"))?;
        require(
            release.trim() == expected,
            "unexpected kernel for the round trip",
        )?;
        if index != 3 {
            extra.push(directory);
        }
    }
    args.truncate(6);
    Ok(extra)
}

pub fn prepare(extra: &[PathBuf]) -> Result<()> {
    if extra.is_empty() {
        return Ok(());
    }
    require(
        extra.len() == 2 && app::requested(),
        "unexpected kernel count or missing app check",
    )?;
    for (i, path) in extra.iter().enumerate() {
        let dest = PathBuf::from(format!("image-{}", i + 1));
        require(
            sha(&path.join("arch/arm64/boot/Image"))? == sha(&dest.join("kernel"))?,
            "alternate kernel copy mismatch",
        )?;
        let cfg = String::from(CFG) + &fs::read_to_string(dest.join("verified.cfg"))?;
        fs::write(
            dest.join("test.initrd"),
            bootconfig(fs::read("ramdisk")?, &cfg),
        )?;
    }
    fs::write("roundtrip.enabled", b"three validated kernels")
}

fn slot(stage: &str) -> Result<usize> {
    if let Some(index) = wal::round(stage) {
        return Ok(index as usize % RELEASES.len());
    }
    match stage {
        "first" | "trial" => Ok(0),
        "update" => Ok(1),
        "prepare" | "verify" => Ok(2),
        _ => Err(io::Error::other("unknown stage in kernel round trip")),
    }
}
pub fn image(stage: &str) -> Result<&'static str> {
    if !Path::new("roundtrip.enabled").is_file() {
        return Ok("");
    }
    Ok(["", "image-1/", "image-2/"][slot(stage)?])
}
pub fn report(result: &mut Value) -> Result<()> {
    let rows = result["runs"]
        .as_array_mut()
        .ok_or_else(|| io::Error::other("missing stages"))?;
    let mut digests = std::collections::BTreeSet::new();
    for row in rows {
        let name = row["name"]
            .as_str()
            .ok_or_else(|| io::Error::other("stage"))?;
        require(
            row["kernel"] == RELEASES[slot(name)?],
            "unexpected kernel booted",
        )?;
        let path = PathBuf::from(image(name)?);
        let kernel = sha(&path.join("kernel"))?;
        digests.insert(kernel.clone());
        row["kernel_sha256"] = json!(kernel);
    }
    require(digests.len() == 3, "expected three distinct kernels")?;
    if wal::cycling() {
        let cuts = result["interruptions"]
            .as_array_mut()
            .ok_or_else(|| io::Error::other("missing repeated interruptions"))?;
        require(
            cuts.len() == wal::CYCLES as usize,
            "incomplete interruption series",
        )?;
        for row in cuts {
            let name = row["name"]
                .as_str()
                .ok_or_else(|| io::Error::other("cycle name"))?;
            let expected = slot(name)?;
            require(row["kernel"] == RELEASES[expected], "wrong recovery kernel")?;
            let known = sha(&PathBuf::from(image(name)?).join("kernel"))?;
            require(digests.contains(&known), "unrecognized interrupted kernel")?;
            row["kernel_sha256"] = json!(known);
        }
    }
    result["same_system_and_vendor"] = json!(true);
    result["hardware_ota_tested"] = json!(false);
    result["kernel_round_trip"] = json!(true);
    Ok(())
}

#[test]
fn planned_order_has_an_older_reader_and_preserves_the_source() {
    let stages = ["first", "update", "prepare", "trial", "verify"];
    assert_eq!(stages.map(|s| slot(s).unwrap()), [0, 1, 2, 0, 2]);
    assert!(slot("restored").is_err());
}
