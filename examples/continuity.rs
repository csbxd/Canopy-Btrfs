// SPDX-License-Identifier: GPL-2.0-only
//! Boot one new, synthetic Btrfs disk with a series of ACK kernels. This
//! program never accepts a disk path, device selector or arbitrary guest input.
#[path = "continuity/mirror.rs"]
mod mirror;
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{Error, Result},
    os::unix::{fs::DirBuilderExt, process::ExitStatusExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};

const BRANCHES: [(&str, &str); 9] = [
    ("android11-5.4", "5.4.302-"),
    ("android12-5.10", "5.10.276-"),
    ("android13-5.10", "5.10.276-"),
    ("android13-5.15", "5.15.227-"),
    ("android14-5.15", "5.15.227-"),
    ("android14-6.1", "6.1.195-"),
    ("android15-6.6", "6.6.165-"),
    ("android16-6.12", "6.12.122-"),
    ("android17-6.18", "6.18.39-"),
];
// Stage, kernel index, expected state on exit, selected root, version read
// from a real /data mount (0 for offline-only steps), simulated interruption.
type Step = (&'static str, usize, &'static str, u64, u64, bool);
const PLAN: [Step; 12] = [
    ("first", 0, "created", 256, 1, false),
    ("update", 1, "original", 256, 2, false),
    ("before", 2, "pending", 256, 0, true),
    ("after", 3, "pending", 258, 0, true),
    ("undo", 4, "original", 256, 2, false),
    ("arm", 5, "armed", 258, 0, false),
    ("trial", 6, "testing", 258, 3, true),
    ("fallback", 7, "original", 256, 2, false),
    ("rearm", 8, "armed", 258, 0, false),
    ("commit", 8, "accepted", 258, 3, true),
    ("verify", 0, "accepted", 258, 3, false),
    ("verify", 8, "accepted", 258, 3, false),
];

const OFFLINE: [Step; 17] = [
    ("guard-setup", 0, "armed", 256, 2, false),
    ("guard-before", 1, "switching", 0, 0, true),
    ("guard-recover1", 2, "armed", 256, 2, false),
    ("guard-rename", 3, "switching", 0, 0, true),
    ("guard-recover2", 4, "armed", 256, 2, false),
    ("guard-after", 5, "switching", 0, 0, true),
    ("guard-before-back", 6, "reverting", 0, 0, true),
    ("guard-after-back", 7, "reverting", 0, 0, true),
    ("guard-recover3", 8, "armed", 256, 2, false),
    ("guard-mount", 0, "testing", 0, 0, true),
    ("guard-recover4", 1, "armed", 256, 2, false),
    ("guard-trial", 2, "testing", 0, 0, true),
    ("guard-recover5", 3, "armed", 256, 2, false),
    ("guard-commit", 8, "accepted", 0, 0, true),
    ("guard-confirm", 0, "accepted", 263, 3, false),
    ("guard-return", 5, "returned", 256, 2, false),
    ("guard-final", 8, "returned", 256, 2, false),
];

const REFUSALS: [Step; 9] = [
    ("guard-arm-cut", 0, "empty", 0, 0, true),
    ("guard-retry-arm", 1, "armed", 256, 2, false),
    ("guard-intent-cut", 2, "armed", 0, 0, true),
    ("guard-accept-cut", 3, "testing", 0, 0, true),
    ("guard-recover-unpublished", 4, "returned", 256, 2, false),
    ("guard-retire-cut", 5, "returned", 0, 0, true),
    ("guard-refuse", 6, "returned", 256, 2, false),
    ("guard-ro", 7, "returned", 256, 0, false),
    ("guard-final", 8, "returned", 256, 2, false),
];

struct Kernel {
    label: &'static str,
    release: String,
    path: PathBuf,
    digest: String,
}
fn need(value: bool, note: &str) -> Result<()> {
    if value {
        Ok(())
    } else {
        Err(Error::other(note.to_owned()))
    }
}
fn hash(path: &Path) -> Result<String> {
    let out = Command::new("sha256sum").arg("--").arg(path).output()?;
    need(out.status.success(), "could not hash image")?;
    let raw = String::from_utf8_lossy(&out.stdout);
    let first = raw.split_whitespace().next().unwrap_or("");
    need(
        first.len() == 64 && first.bytes().all(|x| x.is_ascii_hexdigit()),
        "unexpected digest",
    )?;
    Ok(first.to_owned())
}
fn load(path: &Path, branch: Option<usize>) -> Result<Kernel> {
    let dir = path.canonicalize()?;
    let release = fs::read_to_string(dir.join("include/config/kernel.release"))?
        .trim()
        .to_string();
    let config = fs::read_to_string(dir.join(".config"))?;
    for symbol in [
        "VIRTIO_BLK",
        "VIRTIO_MMIO",
        "BTRFS_FS",
        "BLK_DEV_INITRD",
        "ARM64_4K_PAGES",
    ] {
        let expected = format!("CONFIG_{symbol}=y");
        need(config.lines().any(|l| l == expected), &expected)?;
    }
    let label = if let Some(index) = branch {
        let (label, prefix) = BRANCHES[index];
        need(
            release.starts_with(prefix),
            "kernel order does not match the ACK table",
        )?;
        label
    } else {
        "single"
    };
    let image = dir.join("arch/arm64/boot/Image");
    need(
        image.symlink_metadata()?.is_file() && release.contains("canopy"),
        "expected a lab kernel",
    )?;
    Ok(Kernel {
        label,
        release,
        digest: hash(&image)?,
        path: image,
    })
}
struct Vm(Child);
impl Drop for Vm {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
        }
        let _ = self.0.wait();
    }
}
fn record(log: &str, cut: bool) -> Result<Option<Value>> {
    need(
        ![
            "CANOPY_FAIL",
            "BUG:",
            "WARNING: CPU:",
            "Oops:",
            "Kernel panic",
            "BTRFS error",
            "BTRFS: error",
            "BTRFS critical",
            "BTRFS: critical",
            "Transaction aborted",
            "csum failed",
            "I/O error",
        ]
        .iter()
        .any(|m| log.contains(m)),
        "guest failure or kernel diagnostic",
    )?;
    let prefix = if cut { "CANOPY_CUT " } else { "CANOPY_PASS " };
    let mut matches = log
        .split_inclusive('\n')
        .filter(|s| s.ends_with('\n'))
        .filter_map(|s| s.split_once(prefix));
    let Some((_, json)) = matches.next() else {
        return Ok(None);
    };
    need(matches.next().is_none(), "multiple results")?;
    Ok(Some(serde_json::from_str(json.trim())?))
}
fn boot(index: usize, k: &Kernel, plan: Step) -> Result<Value> {
    let (step, _, phase, active, version, cut) = plan;
    let logfile = format!("{index:02}-{step}.txt");
    eprintln!("{index:02} {} {step}", k.label);
    let legacy = k.release.starts_with("5.4.");
    let mut cmd = Command::new("qemu-system-aarch64");
    if legacy {
        cmd.args(["-cpu", "cortex-a72", "-accel", "tcg"]);
    } else {
        cmd.args(["-cpu", "host", "-accel", "kvm"]);
    }
    let image = Path::new("userdata.img");
    need(
        image.symlink_metadata()?.is_file() && image.metadata()?.len() == 512 << 20,
        "unexpected disk",
    )?;
    let mut vm=Vm(cmd.args(["-machine","virt,gic-version=3,highmem=off","-smp","2","-m","1800",
        "-no-reboot","-nodefaults","-display","none","-monitor","none","-nic","none",
        "-serial",&format!("file:{logfile}"),"-kernel"]).arg(&k.path)
        .args(["-initrd","test.gz","-drive","if=none,id=disk,file=userdata.img,format=raw",
        "-device","virtio-blk-device,drive=disk,serial=CANOPY-LAB-DISK",
        "-append",&format!("console=ttyAMA0 earlycon=pl011,0x9000000 rdinit=/init loglevel=6 panic=1 canopy_boot={step}")])
        .stdin(Stdio::null()).stdout(Stdio::null()).spawn()?);
    let start = Instant::now();
    let mut report = loop {
        need(start.elapsed() < Duration::from_secs(180), "boot timeout")?;
        if let Some(status) = vm.0.try_wait()? {
            let log = fs::read_to_string(&logfile)?;
            let row = record(&log, cut)?.ok_or_else(|| Error::other("no guest result"))?;
            need(
                !cut && status.success() && log.contains("reboot: Power down"),
                "unexpected exit",
            )?;
            break row;
        }
        if let Ok(data) = fs::read(&logfile) {
            need(data.len() <= 4 << 20, "oversized log")?;
            if let Some(r) = record(&String::from_utf8_lossy(&data), cut)?
                && cut
            {
                // The guest parks at the specified step. No OS shutdown request.
                // Never signal a PID supplied by the caller.
                vm.0.kill()?;
                need(vm.0.wait()?.signal() == Some(9), "QEMU was not interrupted")?;
                break r;
            }
        }
        sleep(Duration::from_millis(65));
    };
    drop(vm);
    need(
        report["step"] == step
            && report["kernel"] == k.release
            && report["phase"] == phase
            && report["interrupt_requested"] == cut,
        "unexpected boot result",
    )?;
    if cut && step.starts_with("guard-") {
        need(report["fault"].is_string(), "missed intended interruption")?;
        let saved = format!("{index:02}-fault.img");
        let status = Command::new("cp")
            .args([
                "--reflink=auto",
                "--sparse=always",
                "--no-clobber",
                "userdata.img",
                &saved,
            ])
            .status()?;
        need(status.success(), "could not preserve fault input")?;
    } else {
        need(
            report["snapshot_id"] == 257
                && report["active_id"] == active
                && report["snapshot_kept"] == true
                && report["snapshot_readonly"] == true
                && report["verified_snapshot_version"] == 1
                && report["verified_version"].as_u64().unwrap_or_default() == version
                && report["automatic_rollback"]
                    == (step.starts_with("guard-recover") || matches!(step, "undo" | "fallback")),
            "unexpected storage result",
        )?;
    }
    let check = Command::new("btrfs")
        .args(["check", "--readonly", "userdata.img"])
        .output()?;
    let mut output = check.stdout;
    output.extend(check.stderr);
    fs::write(format!("{index:02}-check.txt"), &output)?;
    need(
        check.status.success() && String::from_utf8_lossy(&output).contains("no error found"),
        "offline btrfs check failed",
    )?;
    report["offline_check"] = json!(true);
    report["qemu_interrupted"] = json!(cut);
    report["image_sha256"] = json!(k.digest);
    report["branch"] = json!(k.label);
    Ok(report)
}

fn main() -> Result<()> {
    let mut args = env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .collect::<Vec<_>>();
    let negative = args
        .first()
        .is_some_and(|v| v == Path::new("--offline-failures"));
    let mirrored = args
        .first()
        .is_some_and(|v| v == Path::new("--mirror-test"));
    let mode = mirrored
        || negative
        || args
            .first()
            .is_some_and(|v| v == Path::new("--offline-test"));
    if mode {
        args.remove(0);
    }
    let steps = if negative {
        &REFUSALS[..]
    } else if mode {
        &OFFLINE[..]
    } else {
        &PLAN[..]
    };
    need(
        matches!(args.len(), 3 | 11),
        "continuity [--offline-test|--offline-failures|--mirror-test] NEW_DIR INITRD ONE_KERNEL_OUTPUT or NEW_DIR INITRD NINE_KERNEL_OUTPUTS (oldest first)",
    )?;
    let kernels = args[2..]
        .iter()
        .enumerate()
        .map(|(i, d)| load(d, (args.len() == 11).then_some(i)))
        .collect::<Result<Vec<_>>>()?;
    let initrd = args[1].canonicalize()?;
    need(
        initrd.is_file() && initrd.metadata()?.len() < 12 << 20,
        "expected the Rust test initramfs",
    )?;
    fs::DirBuilder::new().mode(0o700).create(&args[0])?;
    env::set_current_dir(&args[0])?;
    fs::copy(initrd, "test.gz")?;
    let make = Command::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("lab/mkimage.sh"))
        .args(["userdata.img", "512", "4096"])
        .output()?;
    need(make.status.success(), "unable to create new lab volume")?;
    let mut rows = Vec::new();
    for (index, plan) in steps.iter().enumerate() {
        let kernel = &kernels[if kernels.len() == 1 { 0 } else { plan.1 }];
        let row = boot(index, kernel, *plan)?;
        let phase = rows
            .last()
            .map(|r: &Value| &r["phase"])
            .and_then(Value::as_str)
            .unwrap_or("empty");
        need(row["at_boot"] == phase, "previous durable phase missing")?;
        rows.push(row);
    }
    if mirrored {
        mirror::exercise(kernels.last().unwrap())?;
    }
    let report = json!({"offline_controller":mode,"fresh_image_bytes":512<<20,"same_userdata_image":true,"synthetic":true,
        "physical_device":false,"android_framework":false,"power_loss_simulated":false,
        "kernel_count":kernels.len(),"initramfs_sha256":hash(Path::new("test.gz"))?,
        "runs":rows});
    fs::write("result.json", serde_json::to_string_pretty(&report)? + "\n")?;
    eprintln!(
        "All {} storage boots and offline checks completed.",
        steps.len()
    );
    Ok(())
}

#[test]
fn interruption_records_must_be_complete_and_clean() {
    let partial = "CANOPY_CUT {\"id\":42}";
    assert!(record(partial, true).unwrap().is_none());
    assert!(record(&format!("{partial}\n"), false).unwrap().is_none());
    assert!(record(&format!("{partial}\n"), true).unwrap().is_some());
    assert!(record(&format!("{partial}\nBTRFS: error\n"), true).is_err());
}
