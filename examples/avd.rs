// SPDX-License-Identifier: GPL-2.0-only
//! Cold-boot an isolated ARM64 SDK test system. The only writable block devices
//! are freshly created files. No ADB, host network or physical block devices.
#[path = "avd/app.rs"]
mod app;
#[path = "avd/cache.rs"]
mod cache;
#[path = "avd/direct.rs"]
mod direct;
#[path = "avd/kernel_cycle.rs"]
mod kernel_cycle;
#[path = "avd/oneshot.rs"]
mod oneshot;
#[path = "avd/users.rs"]
mod users;
#[path = "avd/wal.rs"]
mod wal;
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{self, Read, Result, Write},
    os::unix::{fs::DirBuilderExt, net::UnixStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};
const SDK: &str = "c6194eb8ace128b174ea86b5fbc0c78204147123b3b5ce6d0e3d615a06ad31d1";
const CFG: &str = include_str!("../experimental/android/ranchu.cfg");
const SAMPLE: &str = "/data/local/tmp/canopy-state";
const FIRST: &str = "f3cd8248b40248331c4431a3d60698e82b88dbb128df2e850f13bf674ac8f924";
const THIRD: &str = "d3173e2d5d141c795dd17ab81ce37eda8963263f14deda8871f44ca023a6dee3";
const SECOND: &str = "2718c06b11beaf360c2d525ed325c9edb411035c57c11e1416dc198479b5b4d0";

fn require(ok: bool, what: &str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(io::Error::other(what.to_owned()))
    }
}
fn run(tool: &str, args: &[&str]) -> Result<String> {
    let result = Command::new(tool)
        .args(args)
        .stdin(Stdio::null())
        .output()?;
    require(
        result.status.success(),
        &format!("{tool}: {}", String::from_utf8_lossy(&result.stderr)),
    )?;
    Ok(String::from_utf8_lossy(&result.stdout).trim().to_owned())
}
fn sha(path: &Path) -> Result<String> {
    let data = run(
        "sha256sum",
        &[
            "--",
            path.to_str()
                .ok_or_else(|| io::Error::other("UTF-8 path required"))?,
        ],
    )?;
    Ok(data.split_whitespace().next().unwrap_or("").to_owned())
}
fn mkdir(path: impl AsRef<Path>) -> Result<()> {
    fs::DirBuilder::new().mode(0o700).create(path)
}
fn verify_sdk(archive: &Path) -> Result<()> {
    require(
        archive.is_file() && sha(archive)? == SDK,
        "Expected the unmodified Android 16 ARM64 AOSP SDK image, revision 2",
    )
}
fn bootconfig(mut ramdisk: Vec<u8>, cfg: &str) -> Vec<u8> {
    let start = ramdisk.len();
    ramdisk.extend_from_slice(cfg.as_bytes());
    ramdisk.resize(ramdisk.len().next_multiple_of(4), 0);
    let size = (ramdisk.len() - start) as u32;
    let sum = ramdisk[start..].iter().map(|x| u32::from(*x)).sum::<u32>();
    ramdisk.extend_from_slice(&size.to_le_bytes());
    ramdisk.extend_from_slice(&sum.to_le_bytes());
    ramdisk.extend_from_slice(b"#BOOTCONFIG\n");
    ramdisk
}
fn extract(archive: &Path) -> Result<()> {
    run(
        "unzip",
        &[
            "-q",
            archive.to_str().unwrap(),
            "arm64-v8a/encryptionkey.img",
            "arm64-v8a/VerifiedBootParams.textproto",
            "arm64-v8a/kernel-ranchu",
            "arm64-v8a/ramdisk.img",
            "arm64-v8a/system.img",
        ],
    )?;
    fs::rename("arm64-v8a/encryptionkey.img", "metadata.raw")?;
    fs::rename("arm64-v8a/system.img", "system.img")?;
    Ok(())
}
fn stock_images() -> Result<()> {
    let prop = fs::read_to_string("arm64-v8a/VerifiedBootParams.textproto")?;
    let mut cfg = CFG.to_owned();
    for line in prop.lines().filter_map(|s| {
        s.strip_prefix("param: \"")
            .and_then(|v| v.strip_suffix('"'))
    }) {
        let (key, value) = line
            .split_once('=')
            .ok_or_else(|| io::Error::other("malformed SDK parameters"))?;
        require(
            key.starts_with("androidboot.vbmeta."),
            "unexpected verification property",
        )?;
        cfg.push_str(&format!("{key} = \"{value}\"\n"));
    }
    fs::write(
        "test.initrd",
        bootconfig(fs::read("arm64-v8a/ramdisk.img")?, &cfg),
    )?;
    fs::rename("arm64-v8a/kernel-ranchu", "kernel")?;
    Ok(())
}
fn stock_userdata() -> Result<()> {
    let img = "active/userdata.raw";
    fs::File::create_new(img)?.set_len(4 << 30)?;
    run(
        "mkfs.ext4",
        &[
            "-q",
            "-L",
            "data",
            "-m",
            "0",
            "-O",
            "^metadata_csum_seed,^orphan_file,encrypt,quota,project,verity,extra_isize",
            "-b",
            "4096",
            img,
        ],
    )?;
    Ok(())
}

struct Vm(Child, Option<cache::Cache>);
impl Drop for Vm {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
        }
        let _ = self.0.wait();
    }
}
fn log(name: &str) -> Result<String> {
    let mut data = Vec::new();
    fs::File::open(format!("{name}/console.txt"))?
        .take(8 << 20)
        .read_to_end(&mut data)?;
    Ok(String::from_utf8_lossy(&data).into_owned())
}
fn has_init(text: &str) -> bool {
    text.lines()
        .any(|l| l.contains("cryptfs init_user0") && l.contains("exited with status 0 "))
        && text.contains("starting service 'zygote'")
}
fn desktop() -> bool {
    Path::new("desktop.enabled").is_file()
}

// The disposable SDK user has no lock credential. Check the framework and
// launcher as well as properties. The console is a virtio serial device, so
// send command service stdio through a pipe rather than passing hvc fds.
fn await_desktop(s: &mut UnixStream) -> Result<Value> {
    let start = Instant::now();
    loop {
        let services = guest(
            s,
            "getprop sys.boot_completed; getprop sys.user.0.ce_available; getprop init.svc.surfaceflinger; getprop init.svc.zygote",
        )?;
        if services == "1\ntrue\nrunning\nrunning" {
            let status = guest(s, "am get-started-user-state 0 </dev/null 2>&1 | cat")?;
            let foreground = guest(
                s,
                "dumpsys activity activities </dev/null 2>&1 | grep topResumedActivity | head -1",
            )?;
            if status == "RUNNING_UNLOCKED" && foreground.contains("com.android.launcher3/") {
                return Ok(
                    json!({"launcher":"com.android.launcher3","user0":status,"surfaceflinger":"running","zygote":"running","lock_credential":false}),
                );
            }
        }
        require(
            start.elapsed() < Duration::from_secs(155),
            &format!("desktop not ready: {services:?}"),
        )?;
        sleep(Duration::from_secs(1));
    }
}

fn boot(name: &str, disk: &str) -> Result<(Vm, UnixStream)> {
    mkdir(name)?;
    let image = kernel_cycle::image(name)?;
    let kernel = format!("{image}kernel");
    let initrd = if oneshot::enabled() {
        oneshot::select_image(name)?.to_owned()
    } else {
        format!("{image}test.initrd")
    };
    let system = format!("{image}system.img");
    for path in [kernel.as_str(), &initrd, &system, "metadata.raw", disk] {
        require(
            fs::symlink_metadata(path)?.file_type().is_file(),
            "VM input must be a regular file",
        )?;
    }
    let mut machine = Command::new("qemu-system-aarch64");
    if desktop() {
        machine.args(["-global", "virtio-mmio.force-legacy=false"]);
    }
    let cache = cache::Cache::start(name, disk)?;
    machine.args([
        "-machine","virt,gic-version=3,highmem=off","-cpu","host","-accel","kvm","-smp","2","-m","3072",
        "-no-reboot","-nodefaults","-display","none","-nic","none","-monitor","none",
        "-serial",&format!("file:{name}/console.txt"),"-kernel",&kernel,"-initrd",&initrd,
        "-append","console=ttyAMA0 earlycon=pl011,0x9000000 init=/init loglevel=7 printk.devkmsg=on panic=2 8250.nr_uarts=1 bootconfig",
        "-drive",&format!("if=none,id=d0,format=raw,readonly=on,file={system}"),"-device","virtio-blk-device,drive=d0,bus=virtio-mmio-bus.29",
        "-drive","if=none,id=d1,format=raw,file=metadata.raw","-device","virtio-blk-device,drive=d1,bus=virtio-mmio-bus.30",
    ]);
    if let Some(drive) = &cache {
        drive.configure(&mut machine);
    } else {
        machine.args([
            "-drive",
            &format!("if=none,id=d2,format=raw,file={disk}"),
            "-device",
            "virtio-blk-device,drive=d2,bus=virtio-mmio-bus.31",
        ]);
    }
    let mut vm = Vm(
        machine
            .args([
                "-device",
                "virtio-rng-device,bus=virtio-mmio-bus.28",
                "-device",
                "virtio-serial-device,bus=virtio-mmio-bus.27,id=qser",
                "-chardev",
                &format!("socket,id=port0,path={name}/tty,server=on,wait=off"),
                "-device",
                "virtconsole,bus=qser.0,chardev=port0,nr=0",
                "-device",
                "virtio-gpu-device,bus=virtio-mmio-bus.26,xres=720,yres=1280",
                "-chardev",
                &format!("file,id=qlog,path={name}/android.txt"),
                "-device",
                "virtconsole,bus=qser.0,chardev=qlog,nr=1",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()?,
        cache,
    );
    let deadline = Instant::now() + Duration::from_secs(390);
    loop {
        if let Some(cache) = &vm.1 {
            cache.check()?;
        }
        require(
            vm.0.try_wait()?.is_none(),
            "VM exited before Android user 0 initialization, see console.txt",
        )?;
        require(Instant::now() < deadline, "user 0 initialization timed out")?;
        if log(name).is_ok_and(|s| has_init(&s)) {
            break;
        }
        sleep(Duration::from_millis(170));
    }
    let mut stream = UnixStream::connect(format!("{name}/tty"))?;
    stream.set_read_timeout(Some(Duration::from_secs(4)))?;
    stream.set_write_timeout(Some(Duration::from_secs(8)))?;
    // Allow hvc0 to receive the host-open event before the first request.
    stream.write_all(b"\n")?;
    sleep(Duration::from_millis(180));
    Ok((vm, stream))
}
// Only fixed test commands are sent to the SDK image's userdebug serial port.
// Delimiters are split into two quoted parts to exclude terminal input echo.
fn guest(s: &mut UnixStream, cmd: &str) -> Result<String> {
    // All commands here read data or write the same disposable marker.
    // A reconnect can lose a line. A fresh transaction id excludes late replies.
    for _ in 0..3 {
        match exchange(s, cmd) {
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            result => return result,
        }
    }
    Err(io::Error::other(format!(
        "serial timeout while running {cmd}"
    )))
}
fn exchange(s: &mut UnixStream, cmd: &str) -> Result<String> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static SEQ: AtomicU32 = AtomicU32::new(0);
    let id = SEQ.fetch_add(1, Ordering::Relaxed);
    let line = format!("\necho CANOPY_B'EGIN'{id}_; {cmd}; echo CANOPY_EN'D'{id}_\n");
    s.write_all(line.as_bytes())?;
    let start = format!("CANOPY_BEGIN{id}_");
    let end = format!("CANOPY_END{id}_");
    let mut buf = Vec::new();
    let mut chunk = [0; 4096];
    while buf.len() < 65536 {
        let n = s.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        let out = String::from_utf8_lossy(&buf);
        if let Some((_, rest)) = out.split_once(&start)
            && let Some((message, _)) = rest.split_once(&end)
        {
            return Ok(message.replace('\r', "").trim().to_owned());
        }
    }
    Err(io::Error::other("invalid or truncated guest reply"))
}
fn shutdown(name: &str, vm: &mut Vm, s: &mut UnixStream) -> Result<()> {
    let _ = guest(s, "sync; reboot -p");
    let deadline = Instant::now() + Duration::from_secs(24);
    while vm.0.try_wait()?.is_none() {
        require(Instant::now() < deadline, "no clean power down")?;
        sleep(Duration::from_millis(140));
    }
    let text = log(name)?;
    require(
        clean_log(&text),
        "shutdown or kernel check failed, discarding this run",
    )
}
fn clean_log(text: &str) -> bool {
    text.contains("reboot: Power down")
        && text
            .lines()
            .any(|l| l.contains("init: Umounted /dev/block/dm-") && l.contains(":/data opts "))
        && healthy_kernel(text)
}
fn healthy_kernel(text: &str) -> bool {
    !text.split_whitespace().any(|w| w == "BUG:")
        && ![
            "Kernel panic",
            "BTRFS error",
            "BTRFS: error",
            "BTRFS: Transaction aborted",
            "BTRFS critical",
            "BTRFS: critical",
            "WARNING: CPU:",
            "Oops:",
            "csum failed",
            "getting encryption context",
            "failed to decrypt",
            "BTRFS warning",
            "BTRFS: warning",
            "forced readonly",
            "Buffer I/O error on dev",
            "Unable to handle kernel",
            "Failed to insmod",
            "modules from vendor dlkm weren't loaded correctly",
        ]
        .iter()
        .any(|marker| text.contains(marker))
}
fn check_btrfs_durability(options: &str, control: bool) -> Result<()> {
    let has = |word: &str| options.split(',').any(|x| x == word);
    require(
        has("notreelog") != control
            && !has("nobarrier")
            && !has("nologreplay")
            && !has("norecovery")
            && !has("ro"),
        "unexpected Btrfs durability options",
    )
}
fn check_sample(s: &mut UnixStream, digest: &str) -> Result<()> {
    let actual = guest(s, &format!("sha256sum {SAMPLE}"))?;
    require(
        actual.split_whitespace().next() == Some(digest),
        "test payload digest mismatch",
    )
}
fn stage(
    name: &str,
    disk: &str,
    fs_type: &str,
    before: Option<&str>,
    write: Option<&str>,
) -> Result<Value> {
    eprintln!("Booting {name}");
    let (mut vm, mut shell) = boot(name, disk)?;
    let result = (|| -> Result<Value> {
        let state = guest(
            &mut shell,
            "getprop ro.boot.serialno; id -u; getenforce; getprop ro.crypto.type; getprop ro.crypto.state; getprop ro.crypto.metadata.enabled",
        )?;
        require(
            state == "CANOPYEMU\n2000\nEnforcing\nfile\nencrypted\ntrue",
            &format!("unexpected test system state {state}"),
        )?;
        let mount = guest(&mut shell, "grep ' /data ' /proc/mounts")?;
        let fields = mount.split_whitespace().collect::<Vec<_>>();
        require(
            fields.len() == 6
                && fields[0].starts_with("/dev/block/dm-")
                && fields[1] == "/data"
                && fields[2] == fs_type
                && ["rw", "seclabel", "nodev", "nosuid"]
                    .iter()
                    .all(|opt| fields[3].split(',').any(|v| v == *opt)),
            &format!("unexpected Android data mount {mount}"),
        )?;
        if fs_type == "btrfs" {
            check_btrfs_durability(fields[3], Path::new("treelog-control.enabled").is_file())?;
        }
        if let Some(expected) = before {
            check_sample(&mut shell, expected)?;
        }
        if oneshot::enabled() {
            oneshot::check_mount(&mut shell, name, fields[3])?;
            if name == "early" {
                return oneshot::early(&mut shell, fields[3]);
            }
        }
        let recovery = if let Some(version) = wal::previous(name) {
            Some(wal::reopen(&mut shell, version)?)
        } else {
            None
        };
        let after = match write {
            Some("one") => Some(FIRST),
            Some("two") => Some(SECOND),
            Some("three") => Some(THIRD),
            Some(_) => return Err(io::Error::other("unknown test version")),
            None => before,
        };
        if let Some(version) = write {
            let ack = guest(
                &mut shell,
                &format!("printf canopy-android-test-{version} > {SAMPLE} && sync && echo OK"),
            )?;
            require(ack == "OK", "failed to write test file")?;
        }
        check_sample(&mut shell, after.unwrap())?;
        let context = guest(&mut shell, &format!("ls -Zd {SAMPLE}"))?;
        require(
            context.contains("u:object_r:shell_data_file:s0"),
            "unexpected SELinux test file label",
        )?;
        let kernel = guest(&mut shell, "uname -r")?;
        // Only select public mode/flag fields. No key id or material is reported.
        let expected = if fs_type == "f2fs" {
            "v2 modes 1/4 flags 0xa"
        } else {
            "v2 modes 1/4 flags 0x2"
        };
        for directory in ["system_de", "user_de"] {
            let observed = guest(
                &mut shell,
                &format!(
                    "logcat -d -v raw -s vold:I | grep -E '(Verified that /data/{directory}/0 has the encryption policy |Encryption policy of /data/{directory}/0[.]new set to )' | grep -o 'v2 modes [0-9]/[0-9] flags 0x[[:xdigit:]]*' | tail -1"
                ),
            )?;
            require(
                observed == expected,
                &format!("{directory} user 0 policy: expected {expected}, observed {observed}"),
            )?;
        }
        let framework = if desktop() {
            Some(await_desktop(&mut shell)?)
        } else {
            None
        };
        let users = if Path::new("users.enabled").is_file() {
            Some(users::exercise(&mut shell, name, expected)?)
        } else {
            None
        };
        let wal_record = if wal::enabled() {
            Some(wal::before(&mut shell, name)?)
        } else {
            None
        };
        let native = if fs_type == "btrfs" && wal::round(name).is_none() {
            Some(direct::check(&mut shell, name, &kernel, fields[3])?)
        } else {
            None
        };
        let layered_app = if fs_type == "f2fs" && app::requested() {
            Some(app::exercise(&mut shell, name, true)?)
        } else {
            None
        };
        let boot_completed = guest(&mut shell, "getprop sys.boot_completed")? == "1";
        let ce = guest(&mut shell, "getprop sys.user.0.ce_available")? == "true";
        let mut row = json!({"name":name,"kernel":kernel,"fs":fs_type,"mount_options":fields[3],
            "userdata_dm_mapping":true,"fbe":true,"metadata_encryption":true,"user0_de_policy":expected,
            "selinux_enforcing":true,"file_context_verified":true,"init_user0":true,
            "boot_completed_observed":boot_completed,"ce_available_observed":ce,
            "before_sha256":before,"after_sha256":after});
        if let Some(observed) = framework {
            require(boot_completed && ce, "lost boot or CE state")?;
            row["framework"] = observed;
        }
        if let Some(observed) = layered_app {
            row["app"] = observed;
        }
        if let Some(observed) = users {
            row["background_user"] = observed;
        }
        if let Some(test) = recovery {
            row["sqlite_recovery"] = test;
            require(
                !log(name)?.contains("start tree-log replay")
                    || Path::new("treelog-control.enabled").is_file(),
                "unexpected Btrfs tree log replay in full commit mode",
            )?;
        }
        if wal::cycling() && wal::round(name).is_some() {
            row["private_image_sha256"] = json!(app::private_hash(&mut shell)?);
        }
        if let Some(test) = wal_record {
            row["wal"] = test;
        }
        if let Some(test) = native {
            row["native_btrfs"] = test;
        }
        Ok(row)
    })();
    if oneshot::enabled() && matches!(name, "early" | "trial") && result.is_ok() {
        return oneshot::cut(vm, name, result?);
    }
    if wal::interrupt_test() && wal::round(name).is_some() && result.is_ok() {
        return wal::interrupt(vm, shell, result?);
    }
    let clean = shutdown(name, &mut vm, &mut shell);
    let mut row = result?;
    clean?;
    row["clean_shutdown"] = json!(true);
    fs::write(
        format!("{name}/result.json"),
        serde_json::to_string_pretty(&row)?,
    )?;
    Ok(row)
}
fn native_matrix() -> Result<Value> {
    let disk = "active/userdata.raw";
    let initial = stage("first", disk, "btrfs", None, Some("one"))?;
    let mut cycles = Vec::new();
    let extra = if wal::cycling() {
        for number in 1..=wal::CYCLES {
            let row = stage(
                &format!("cut-{number:02}"),
                disk,
                "btrfs",
                Some(FIRST),
                None,
            )?;
            require(
                row["qemu_sigkill"] == true
                    && row["userdata_cache"]["lost_sector_bytes"]
                        .as_u64()
                        .unwrap_or(0)
                        > 0
                    && row["private_image_sha256"]
                        == initial["native_btrfs"]["app"]["private_after_sha256"],
                "unexpected result during consecutive restarts",
            )?;
            cycles.push(row);
        }
        None
    } else if wal::interrupt_test() {
        Some(stage("interrupted", disk, "btrfs", Some(FIRST), None)?)
    } else {
        None
    };
    let updated = stage("update", disk, "btrfs", Some(FIRST), Some("two"))?;
    let prepared = stage("prepare", disk, "btrfs", Some(SECOND), None)?;
    let trial = stage("trial", disk, "btrfs", Some(FIRST), Some("three"))?;
    let original = stage("verify", disk, "btrfs", Some(SECOND), None)?;
    if app::requested() {
        app::verify_history(
            [&initial, &updated, &prepared, &trial, &original]
                .map(|row| &row["native_btrfs"]["app"]),
        )?;
    }
    if wal::enabled() {
        wal::verify([&initial, &updated, &prepared, &trial, &original])?;
    }
    let a = &prepared["native_btrfs"]["selection"];
    let b = &trial["native_btrfs"]["selection"];
    let c = &original["native_btrfs"]["selection"];
    require(
        a["next_id"].is_u64()
            && a["next_id"] == b["active_id"]
            && b["next_id"] == c["active_id"]
            && a["active_id"] == c["active_id"]
            && a["active_id"] != b["active_id"]
            && a["snapshot_id"] == c["snapshot_id"],
        "unexpected native snapshot boot order",
    )?;
    let mut report = json!({"host_snapshot":false,"metadata_in_snapshot":false,"disk_files":1,
        "sdk_archive_sha256":SDK,"hardware_wrapped_key_tested":false,
        "full_android_boot_required":false,"virtual_device":true,"runs":[initial,updated,prepared,trial,original]});
    if !cycles.is_empty() {
        report["interruptions"] = json!(cycles);
        report["physical_power_loss_tested"] = json!(false);
        report["notreelog"] = json!(true);
    }
    if let Some(interrupted) = extra {
        let full = !Path::new("treelog-control.enabled").is_file();
        let replay = log("update")?.contains("start tree-log replay");
        for boot in [&interrupted, &report["runs"][1]] {
            let mut options = boot["mount_options"].as_str().unwrap_or("").split(',');
            require(
                options.any(|opt| opt == "notreelog") == full,
                "unexpected tree log mount option",
            )?;
        }
        require(
            replay != full,
            "tree log replay observation did not match the requested test",
        )?;
        report["tree_log_replay_observed"] = json!(replay);
        report["notreelog"] = json!(full);
        report["interrupted_boot"] = interrupted;
        report["physical_power_loss_tested"] = json!(false);
    }
    Ok(report)
}

fn matrix(fs_type: &str) -> Result<Value> {
    let active = "active/userdata.raw";
    let initial = stage("first", active, fs_type, None, Some("one"))?;
    run(
        "btrfs",
        &["subvolume", "snapshot", "-r", "active", "checkpoint"],
    )?;
    require(
        run(
            "btrfs",
            &["property", "get", "-t", "subvol", "checkpoint", "ro"],
        )? == "ro=true",
        "snapshot must be read only",
    )?;
    let update = stage("update", active, fs_type, Some(FIRST), Some("two"))?;
    let current = stage("current", active, fs_type, Some(SECOND), None)?;
    run("btrfs", &["subvolume", "snapshot", "checkpoint", "clone"])?;
    let clone = stage("restored", "clone/userdata.raw", fs_type, Some(FIRST), None)?;
    let final_check = stage("final", active, fs_type, Some(SECOND), None)?;
    if app::requested() {
        app::verify_history(
            [&initial, &update, &current, &clone, &final_check].map(|row| &row["app"]),
        )?;
    }
    Ok(
        json!({"host_snapshot":"read-only Btrfs subvolume holding the whole virtual userdata disk",
        "metadata_in_snapshot":false,"sdk_archive_sha256":SDK,"hardware_wrapped_key_tested":false,
        "full_android_boot_required":false,"virtual_device":true,"runs":[initial,update,current,clone,final_check]}),
    )
}
fn main() -> Result<()> {
    let mut args: Vec<_> = env::args_os().skip(1).collect();
    let repeated = args.first().is_some_and(|v| v == "--cache-cycle");
    let roundtrip = repeated || args.first().is_some_and(|v| v == "--roundtrip");
    let trial_test = args.first().is_some_and(|v| v == "--trial-recovery");
    let app = roundtrip || trial_test || args.first().is_some_and(|v| v == "--app");
    let users = args.first().is_some_and(|v| v == "--users");
    let legacy = args.first().is_some_and(|v| v == "--wal-treelog-control");
    let loss = args.first().is_some_and(|v| v == "--cache-loss");
    let partial = args.first().is_some_and(|v| v == "--cache-partial");
    let cut = repeated
        || loss
        || partial
        || legacy
        || args
            .first()
            .is_some_and(|v| v == "--wal-restart" || v == "--wal-full-commit");
    let wal = cut || trial_test || args.first().is_some_and(|v| v == "--wal");
    let full = app || users || wal || args.first().is_some_and(|v| v == "--desktop");
    if full {
        args.remove(0);
    }
    let extra = if roundtrip {
        kernel_cycle::targets(&mut args)?
    } else {
        vec![]
    };
    let layered_app = if app && args.len() == 5 && args[0] == "f2fs" {
        let apk = PathBuf::from(&args[4]).canonicalize()?;
        direct::validate_apk(&apk)?;
        args.pop();
        Some(apk)
    } else {
        None
    };
    let (archive, output, product) = match &args[..] {
        [profile, archive, output] if profile == "ext4" || profile == "reject" => {
            (archive, output, None)
        }
        [profile, archive, output, kernel] if profile == "f2fs" => {
            (archive, output, Some(direct::Product::layered(kernel)?))
        }
        [profile, archive, output, kernel, apk, meter]
            if profile == "btrfs" || profile == "branch" =>
        {
            (
                archive,
                output,
                Some(direct::Product::new(kernel, apk, meter)?),
            )
        }
        _ => {
            return Err(io::Error::other(
                "avd ext4|reject SDK.zip NEW_DIRECTORY, avd f2fs SDK.zip NEW_DIRECTORY KERNEL_OUT, or avd btrfs|branch SDK.zip NEW_DIRECTORY KERNEL_OUT Canopy.apk GUEST_BIN",
            ));
        }
    };
    if app {
        require(
            args[0] == "branch" || layered_app.is_some(),
            "--app requires branch or f2fs with a pinned APK",
        )?;
    }
    if wal {
        require(args[0] == "branch", "--wal requires branch")?;
    }
    if full {
        require(product.is_some(), "--desktop requires the virtual product")?;
    }
    let archive = PathBuf::from(archive).canonicalize()?;
    verify_sdk(&archive)?;
    mkdir(output)?;
    env::set_current_dir(output)?;
    require(
        run("stat", &["-f", "-c", "%T", "."])? == "btrfs",
        "choose a Btrfs host directory",
    )?;
    if full {
        fs::write("desktop.enabled", b"require the framework and CE")?;
    }
    if app {
        fs::write("app.enabled", b"exercise the release APK")?;
    }
    if wal {
        fs::write(
            "wal.enabled",
            b"hold SQLite open during the native snapshot",
        )?;
    }
    if trial_test {
        fs::write("oneshot.enabled", b"explicit subvolume for a single boot")?;
    }
    if users {
        fs::write("users.enabled", b"exercise secondary user")?;
    }
    if repeated {
        fs::write("repeated.enabled", b"twelve consecutive hard stops")?;
        fs::write("cache.enabled", b"alternate")?;
    }
    if loss || partial {
        fs::write("cache.enabled", if loss { "all" } else { "partial" })?;
    }
    if legacy {
        fs::write("treelog-control.enabled", b"explicit negative test only")?;
    }
    if cut {
        fs::write(
            "interrupt.enabled",
            b"terminate our own disposable virtual machine during an open transaction",
        )?;
    }
    if let Some(apk) = layered_app {
        mkdir("seed")?;
        fs::copy(apk, "seed/Canopy.apk")?;
        direct::validate_apk(Path::new("seed/Canopy.apk"))?;
    }
    extract(&archive)?;
    run("btrfs", &["subvolume", "create", "active"])?;
    run(
        "btrfs",
        &["property", "set", "active", "compression", "zstd"],
    )?;
    let mut result = if let Some(product) = product {
        let branch = args[0] == "branch";
        product.prepare(branch, &extra)?;
        kernel_cycle::prepare(&extra)?;
        if trial_test {
            oneshot::exercise()?
        } else if branch {
            native_matrix()?
        } else {
            matrix(product.name())?
        }
    } else {
        stock_images()?;
        if args[0] == "reject" {
            direct::negative_control()?
        } else {
            stock_userdata()?;
            matrix("ext4")?
        }
    };
    if full {
        result["full_android_boot_required"] = json!(true);
        if roundtrip {
            kernel_cycle::report(&mut result)?;
        } else {
            result["kernel_sha256"] = json!(sha(Path::new("kernel"))?);
        }
        result["cuttlefish_graphics_build"] = json!("17174557");
        result["physical_hardware_tested"] = json!(false);
    }
    fs::write("result.json", serde_json::to_string_pretty(&result)? + "\n")?;
    eprintln!("Virtual storage assertions passed. See result.json");
    Ok(())
}
#[test]
fn android_must_start_user_zero_successfully() {
    let trace = "cryptfs init_user0) exited with status 0 waiting\nstarting service 'zygote'";
    assert!(has_init(trace));
    assert!(!has_init(&trace.replace("status 0 ", "status 25 ")));
    assert!(!has_init(&trace.replace("zygote", "surfaceflinger")));
}
#[test]
fn bootconfig_sizes_include_zero_alignment() {
    let data = bootconfig(vec![0; 3], "aa");
    assert_eq!(data.len(), 28);
    assert_eq!(u32::from_le_bytes(data[8..12].try_into().unwrap()), 5);
    assert_eq!(u32::from_le_bytes(data[12..16].try_into().unwrap()), 194);
    assert_eq!(&data[16..], b"#BOOTCONFIG\n");
}

#[test]
fn shutdown_requires_a_completed_unmount_and_no_kernel_failure() {
    let ok = "init: Umounted /dev/block/dm-1:/data opts rw,seclabel\nreboot: Power down";
    assert!(clean_log(ok));
    assert!(clean_log(&format!("DEBUG: sample\n{ok}")));
    for error in [
        "BUG: sample",
        "BTRFS: error",
        "BTRFS: Transaction aborted",
        "fscrypt: Error -2 getting encryption context",
        "BTRFS warning",
        "Failed to insmod",
        "WARNING: CPU: 0",
    ] {
        assert!(!clean_log(&format!("{error}\n{ok}")));
    }
    assert!(!clean_log(&ok.replace("Umounted", "Cannot umount")));
}

#[test]
fn full_commits_and_barriers_are_required_on_the_default_product() {
    let normal = "rw,compress=zstd:3,notreelog,subvolid=256";
    assert!(check_btrfs_durability(normal, false).is_ok());
    assert!(check_btrfs_durability("rw,subvolid=256", false).is_err());
    assert!(check_btrfs_durability("rw,subvolid=256", true).is_ok());
    assert!(check_btrfs_durability(normal, true).is_err());
    for bad in ["nobarrier", "ro", "nologreplay", "norecovery"] {
        assert!(check_btrfs_durability(&format!("{normal},{bad}"), false).is_err());
    }
}
