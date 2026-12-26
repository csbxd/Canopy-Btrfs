// SPDX-License-Identifier: GPL-2.0-only
//! Test product integration. No device paths, commands or credentials are
//! accepted from the operator. The only shell is the private VM console.
use super::*;
use std::os::unix::fs::PermissionsExt;

const APK_V2: &str = "34495ee00701b23c979b34a57f95155ea0bc7d06902646692c106d7b19dd12b2";
const MANAGER_V2: &str = "241021c5c51c5efbcb66d4e4a48ab13d9c5da23a714aa9de1c2af6e197d4e2f2";
const APK_V3: &str = "c8da01122aec558c3b0af0abaeea03231e6fee9e6b8af67c8c7362370ea798b2";
const MANAGER_V3: &str = "c83338312e3bc2dfb2136e655bff796f8e1334bb358926d05b2c5e7c21528cde";
const APK_V4: &str = "cb3120ce894fe7a150f799a3d213a4b2c62d31f08885c1d3869ce4645babc4a3";
const MANAGER_V4: &str = "b829a2e166e33f2647b9a737fd2489d42eb56c33a18296dc20a66d8c3cb29325";
pub fn validate_apk(apk: &Path) -> Result<()> {
    manager_for(apk).map(|_| ())
}
fn manager_for(apk: &Path) -> Result<&'static str> {
    require(apk.is_file(), "expected signed Canopy APK file")?;
    match sha(apk)?.as_str() {
        APK_V2 => Ok(MANAGER_V2),
        APK_V3 => Ok(MANAGER_V3),
        APK_V4 => Ok(MANAGER_V4),
        _ => Err(io::Error::other(
            "expected a pinned Canopy ARM64 test release",
        )),
    }
}
const ZEROES: &str = "bb9f8df61474d25e71fa00722318cd387396ca1736605e1248821cc0de3d3af8";
#[path = "../../native/src/virtual_kernel.rs"]
mod virtual_kernel;

pub struct Product {
    kernel: PathBuf,
    helpers: Option<(PathBuf, PathBuf)>,
}
impl Product {
    pub fn layered(obj: &std::ffi::OsStr) -> Result<Self> {
        let kernel = fs::canonicalize(obj)?;
        let release = fs::read_to_string(kernel.join("include/config/kernel.release"))?;
        require(
            virtual_kernel::supported(&release)
                || matches!(
                    release.trim(),
                    "6.1.195-4k-canopy-lab-genksyms-android"
                        | "5.15.227-4k-canopy-lab-genksyms-android"
                        | "5.10.276-4k-canopy-lab-genksyms-android"
                ),
            "expected a virtual Android F2FS test kernel",
        )?;
        Ok(Self {
            kernel,
            helpers: None,
        })
    }
    pub fn name(&self) -> &'static str {
        if self.helpers.is_some() {
            "btrfs"
        } else {
            "f2fs"
        }
    }
    pub fn new(
        obj: &std::ffi::OsStr,
        apk: &std::ffi::OsStr,
        meter: &std::ffi::OsStr,
    ) -> Result<Self> {
        let kernel = fs::canonicalize(obj)?;
        let apk = fs::canonicalize(apk)?;
        let meter = fs::canonicalize(meter)?;
        manager_for(&apk)?;
        require(
            meter.is_file() && fs::metadata(&meter)?.len() < 8 << 20,
            "expected a locally built Rust guest test binary",
        )?;
        require(
            virtual_kernel::supported(&fs::read_to_string(
                kernel.join("include/config/kernel.release"),
            )?),
            "use only the virtual Android kernel profile",
        )?;
        Ok(Self {
            kernel,
            helpers: Some((apk, meter)),
        })
    }
    pub fn prepare(&self, branch: bool, extra: &[PathBuf]) -> Result<()> {
        let script =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("experimental/android/virtual-product.sh");
        let log = fs::File::create_new("product.log")?;
        let status = Command::new("bash")
            .env("CANOPY_FULL_ANDROID", if desktop() { "1" } else { "0" })
            .arg(script)
            .arg(&self.kernel)
            .arg(if branch { "branch" } else { self.name() })
            .args(extra)
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log)
            .status()?;
        require(status.success(), "virtual product failed, see product.log")?;
        let cfg = String::from(CFG) + &fs::read_to_string("verified.cfg")?;
        fs::write("test.initrd", bootconfig(fs::read("ramdisk")?, &cfg))?;
        if oneshot::enabled() {
            oneshot::prepare(&cfg)?;
        }
        let Some((apk, meter)) = &self.helpers else {
            let image = "active/userdata.raw";
            fs::File::create_new(image)?.set_len(2 << 30)?;
            run(
                "make_f2fs",
                &[
                    "-g",
                    "android",
                    "-b",
                    "4096",
                    "-w",
                    "4096",
                    "-t",
                    "0",
                    "-O",
                    "encrypt,extra_attr,project_quota,verity,casefold",
                    "-C",
                    "utf8",
                    "-l",
                    "CANOPY_F2FS",
                    image,
                ],
            )?;
            return Ok(());
        };
        mkdir("seed")?;
        mkdir("seed/@userdata")?;
        mkdir("seed/.canopy")?;
        let status = Command::new("unzip")
            .arg("-p")
            .arg(apk)
            .arg("lib/arm64-v8a/libcanopy_kernel.so")
            .stdout(fs::File::create_new("seed/manager")?)
            .status()?;
        require(
            status.success() && sha(Path::new("seed/manager"))? == manager_for(apk)?,
            "wrong APK manager",
        )?;
        fs::copy(meter, "seed/meter")?;
        if app::requested() {
            fs::copy(apk, "seed/Canopy.apk")?;
        }
        for name in ["seed/manager", "seed/meter"] {
            fs::set_permissions(name, fs::Permissions::from_mode(0o700))?;
        }
        if branch {
            fs::write("seed/virtual-branch", b"Canopy disposable AVD 36\n")?;
        }
        if oneshot::enabled() {
            fs::write("seed/oneshot", b"no default subvolume changes")?;
        }
        make_volume(branch)
    }
}

fn make_volume(branch: bool) -> Result<()> {
    let volume = "active/userdata.raw";
    fs::File::create_new(volume)?.set_len(2 << 30)?;
    run(
        "mkfs.btrfs",
        &[
            "--nodiscard",
            "-q",
            "-s4096",
            "-n16384",
            "-m",
            "single",
            "-d",
            "single",
            "-O",
            "^block-group-tree,free-space-tree,no-holes",
            "-L",
            "CANOPY_AVD",
            "-r",
            "seed",
            "-u",
            if branch {
                "default:@userdata"
            } else {
                "rw:@userdata"
            },
            volume,
        ],
    )?;
    run("btrfs", &["check", "--readonly", volume])?;
    Ok(())
}

/// The untouched SDK has an ext4 fstab. A failed first boot must leave this
/// fresh standalone Btrfs test image intact. Never reuse a live disk.
pub fn negative_control() -> Result<Value> {
    mkdir("seed")?;
    mkdir("seed/@userdata")?;
    make_volume(false)?;
    let vol = "active/userdata.raw";
    let before = sha(Path::new(vol))?;
    let result = boot("negative", vol);
    if let Ok((mut vm, mut stream)) = result {
        shutdown("negative", &mut vm, &mut stream)?;
        return Err(io::Error::other(
            "unexpected success mounting the negative control",
        ));
    }
    let text = log("negative")?;
    require(
        text.contains("Invalid ext4 superblock on '/dev/block/vdc'")
            && text.contains("No key found in /metadata/vold/metadata_encryption/key")
            && text.contains("reason: init_user0_failed")
            && text.contains("reboot: Restarting system")
            && !has_init(&text)
            && !text.contains("Kernel panic"),
        "unexpected reason for mount failure",
    )?;
    require(sha(Path::new(vol))? == before, "control disk changed")?;
    run("btrfs", &["check", "--readonly", vol])?;
    Ok(
        json!({"sdk_archive_sha256":SDK,"fstab_type":"ext4","test_volume":"Btrfs @userdata",
      "metadata_disk":"fresh SDK template","reason":"init_user0_failed","ext4_probe_accepted":false,
      "metadata_key_preexisting":false,"test_disk_unchanged":true,"test_disk_sha256":before,
      "offline_check_passed":true,"virtual_device":true}),
    )
}

// su is part of this disposable AOSP userdebug build. No ADB server or phone
// is connected, and all commands below are scoped to the test kernel and files.
pub(super) fn admin(s: &mut UnixStream, command: &str) -> Result<String> {
    require(
        !command.contains(['\'', '\n', '\r']),
        "unexpected shell character",
    )?;
    // A mutating guest command must never be replayed after a serial timeout.
    let text = exchange(
        s,
        &format!("/system/xbin/su 0 sh -c '{command} && echo TEST_OK'"),
    )?;
    match text.strip_suffix("TEST_OK") {
        Some(output) => Ok(output.trim().to_owned()),
        None => Err(io::Error::other(format!("guest test step failed: {text}"))),
    }
}
fn manager(s: &mut UnixStream, command: &str) -> Result<Value> {
    let data = admin(s, &format!("/mnt/canopy/manager data {command}"))?;
    let row: Value = serde_json::from_str(&data)?;
    require(
        row["engine"] == "userdata" && row["fs"] == "btrfs",
        "wrong manager target",
    )?;
    Ok(row)
}
fn identity(row: &Value) -> Result<(&str, &str)> {
    let list = row["snapshots"]
        .as_array()
        .ok_or_else(|| io::Error::other("expected snapshots"))?;
    require(
        list.len() == 1 && list[0]["label"] == "CanopyAVD" && list[0]["readOnly"] == true,
        "expected one read-only test snapshot",
    )?;
    let key = list[0]["name"].as_str().unwrap_or("");
    let uuid = list[0]["uuid"].as_str().unwrap_or("");
    require(
        key.starts_with("cp-")
            && key.len() <= 100
            && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && uuid.len() == 32
            && uuid.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid test snapshot identity",
    )?;
    Ok((key, uuid))
}
pub fn check(s: &mut UnixStream, stage: &str, kernel: &str, options: &str) -> Result<Value> {
    let mounted = if stage == "trial" {
        "subvol=/@canopy-trial"
    } else {
        "subvol=/@userdata"
    };
    require(
        virtual_kernel::supported(kernel)
            && options.split(',').any(|opt| opt == mounted)
            && options
                .split(',')
                .any(|opt| opt.starts_with("compress=zstd")),
        "wrong virtual filesystem profile",
    )?;
    if stage == "first" {
        let ack = exchange(
            s,
            "head -c 4194304 /dev/zero > /data/local/tmp/canopy-corpus && sync && echo OK",
        )?;
        require(ack == "OK", "failed to write compression corpus")?;
    }
    let contents = guest(s, "sha256sum /data/local/tmp/canopy-corpus")?;
    require(
        contents.split_whitespace().next() == Some(ZEROES),
        "corpus mismatch",
    )?;
    admin(
        s,
        "mkdir -m 700 /mnt/canopy && mount -t btrfs -o nosuid,nodev,subvolid=5 /dev/block/mapper/userdata /mnt/canopy",
    )?;
    let mut exercised = None;
    let checked = (|| -> Result<Value> {
        if app::requested() {
            exercised = Some(app::exercise(s, stage, false)?);
        }
        if stage == "first" {
            // mkfs --rootdir preserves the unprivileged host owner's numeric UID.
            admin(
                s,
                "cd /mnt/canopy && chown 0:0 . .canopy manager meter && chmod 700 . .canopy manager meter",
            )?;
            admin(s, "/mnt/canopy/manager data policy zstd")?;
            admin(s, "/mnt/canopy/manager data snapshot CanopyAVD")?;
        }
        let selection = match stage {
            "prepare" | "trial" | "verify" | "retry" => {
                let step = if stage == "trial" { "return" } else { stage };
                let r: Value = serde_json::from_str(&admin(
                    s,
                    &format!("/mnt/canopy/meter avd-branch {step}"),
                )?)?;
                require(
                    r["stage"] == step && r["versions_checked"] == true,
                    "branch selection failed",
                )?;
                Some(r)
            }
            _ => None,
        };
        if stage == "trial" {
            let sample: Value = serde_json::from_str(&admin(s, "/mnt/canopy/meter avd-measure")?)?;
            check_usage(&sample)?;
            let refusal = admin(s, "/mnt/canopy/manager data status 2>&1 || echo REJECTED")?;
            require(
                refusal.contains("mount identity mismatch") && refusal.ends_with("REJECTED"),
                "manager should reject an alternate active subvolume",
            )?;
            return Ok(
                json!({"selection":selection,"sample":sample,"alternate_mount_refused":true,
                "read_only":true, "snapshot_sample_sha256":FIRST}),
            );
        }
        let status = manager(s, "status")?;
        require(status["policy"] == "zstd", "missing compression property")?;
        let (key, uuid) = identity(&status)?;
        let path = format!("/mnt/canopy/.canopy/{key}/local/tmp");
        let saved = admin(
            s,
            &format!("sha256sum {path}/canopy-state {path}/canopy-corpus"),
        )?;
        let hashes = saved
            .lines()
            .filter_map(|l| l.split_whitespace().next())
            .collect::<Vec<_>>();
        require(
            hashes == [FIRST, ZEROES],
            "native snapshot content mismatch",
        )?;
        let usage: Value = serde_json::from_str(&admin(s, "/mnt/canopy/meter avd-measure")?)?;
        check_usage(&usage)?;
        if stage == "final" {
            admin(s, &format!("/mnt/canopy/manager data drop {key} {uuid}"))?;
            require(
                manager(s, "status")?["snapshots"] == json!([]),
                "test snapshot not deleted",
            )?;
        }
        let mut result = json!({"manager_sha256":sha(Path::new("seed/manager"))?,"snapshot_sample_sha256":FIRST,
            "snapshot_corpus_sha256":ZEROES,"read_only":true,"dropped":stage=="final",
            "policy":"zstd","sample":usage});
        if wal::enabled() {
            result["snapshot_wal_sha256"] = json!(wal::after(s, stage, &path)?);
        }
        if let Some(record) = selection {
            result["selection"] = record;
        }
        Ok(result)
    })();
    let release = admin(s, "umount /mnt/canopy && rmdir /mnt/canopy");
    let mut report = checked?;
    release?;
    if let Some(test) = exercised {
        report["app"] = test;
    }
    Ok(report)
}

#[test]
fn reject_invalid_snapshot_identifiers() {
    for invalid in ["cp-hi;true", "cp-../x", "cp-1\nfoo", "cp-1'", "cp-1*"] {
        let data = json!({"snapshots":[{"label":"CanopyAVD","name":invalid,"readOnly":true,"uuid":"0".repeat(32)}]});
        assert!(identity(&data).is_err());
    }
}

fn check_usage(usage: &Value) -> Result<()> {
    require(
        usage["encoded"] == 4194304
            && usage["methods"] == 8
            && usage["encrypted_extents"] == usage["extents"]
            && usage["policy_version"] == 2,
        "missing encryption or Zstd on the synthetic file",
    )
}
