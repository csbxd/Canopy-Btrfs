// SPDX-License-Identifier: GPL-2.0-only
#[cfg(all(feature = "guest", not(feature = "lkl"), not(feature = "embedded")))]
mod avd_branch;
mod btrfs;
#[cfg(all(feature = "embedded", not(feature = "lkl"), target_os = "android"))]
mod capacity;
#[cfg(all(feature = "guest", not(feature = "lkl"), not(feature = "embedded")))]
mod continuity;
#[cfg(all(
    feature = "dual-controller",
    target_os = "android",
    not(any(feature = "lkl", feature = "embedded", feature = "guest"))
))]
mod dual;
mod health;
#[cfg(not(feature = "lkl"))]
mod lab;
#[cfg(all(feature = "guest", not(feature = "lkl")))]
mod layer;
#[cfg(not(feature = "lkl"))]
mod live;
#[cfg(feature = "lkl")]
mod lkl;
#[cfg(feature = "local-recovery")]
mod local_recovery;
#[cfg(all(feature = "guest", not(feature = "lkl")))]
mod metadata;
#[cfg(all(
    feature = "preboot-lab",
    target_os = "linux",
    not(any(feature = "guest", feature = "embedded", feature = "lkl"))
))]
mod preboot;
#[cfg(any(
    all(feature = "recovery", not(feature = "lkl"), not(feature = "embedded")),
    feature = "local-recovery"
))]
mod recovery;
#[cfg(all(
    feature = "recovery-lab",
    target_os = "android",
    not(feature = "lkl"),
    not(feature = "embedded")
))]
mod recovery_device;
#[cfg(any(
    feature = "local-recovery",
    all(
        any(
            feature = "guest",
            all(target_os = "linux", feature = "preboot-lab"),
            all(
                target_os = "android",
                any(feature = "recovery-lab", feature = "ufs-lab")
            )
        ),
        not(feature = "lkl"),
        not(feature = "embedded")
    )
))]
mod recovery_sample;
#[cfg(any(
    feature = "local-recovery",
    all(
        target_os = "android",
        feature = "ufs-lab",
        not(any(feature = "lkl", feature = "embedded", feature = "guest"))
    )
))]
mod restart_data;
#[cfg(feature = "embedded")]
mod seed;
#[cfg(all(feature = "startup", not(any(feature = "lkl", feature = "embedded"))))]
mod startup;
mod sys;
#[cfg(all(
    feature = "ufs-lab",
    target_os = "android",
    not(any(feature = "lkl", feature = "embedded", feature = "guest"))
))]
#[path = "preboot/ufs.rs"]
mod ufs;
#[cfg(all(feature = "guest", not(feature = "lkl")))]
mod virtual_kernel;
mod volume;
use crate::{sys::*, volume::*};
// Cargo attaches build.rs's native link directives to the package library.
// The LKL binary does not otherwise need the capacity planner.
#[cfg(feature = "lkl")]
use canopy as _;
use serde_json::Value;
use std::io::{self, BufRead, Read, Result, Write};
struct Exact<'a> {
    reader: &'a mut dyn Read,
    remaining: u64,
}
impl Read for Exact<'_> {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
        let n = buf.len().min(self.remaining as usize);
        if n == 0 {
            return Ok(0);
        }
        let count = self.reader.read(&mut buf[..n])?;
        if count == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "short import"));
        }
        self.remaining -= count as u64;
        Ok(count)
    }
}

fn op(volume: Volume, args: &[&str], input: &mut dyn Read) -> Result<Option<Value>> {
    match args {
        ["status"] | ["init"] => return Ok(Some(volume.status(ACTIVE)?)),
        ["status", id] => return Ok(Some(volume.status(id)?)),
        ["optimize", uuid, generation, policy] => {
            return volume.optimize(uuid, generation, policy).map(Some);
        }
        ["scrub"] => return volume.scrub().map(Some),
        ["compare", key, uuid] => return volume.compare(key, uuid, None).map(Some),
        ["compare-pair", left, left_uuid, right, right_uuid] => {
            return volume
                .compare(left, left_uuid, Some((right, right_uuid)))
                .map(Some);
        }
        ["keep", name, uuid, flag @ ("on" | "off")] => {
            volume.set_kept(name, uuid, *flag == "on")?
        }
        ["snapshot", label] => {
            volume.save(label).ctx("create read-only snapshot")?;
        }
        ["drop", name, uuid] => volume.delete_snapshot(name, uuid).ctx("delete snapshot")?,
        #[cfg(feature = "embedded")]
        ["grow", size] => volume.grow(size).ctx("grow volume")?,
        ["policy", policy] => volume.policy(policy).ctx("set compression")?,
        ["put", name] | ["replace", name] => volume
            .import(name, &mut *input, args[0] == "replace")
            .ctx("import file")?,
        ["put", name, len] | ["replace", name, len] => {
            let remaining = len
                .parse::<u64>()
                .map_err(|_| invalid("invalid byte count"))?;
            if remaining > MAX_FILE {
                return err(libc::EFBIG);
            }
            volume
                .import(
                    name,
                    Exact {
                        reader: input,
                        remaining,
                    },
                    args[0] == "replace",
                )
                .ctx("import")?;
        }
        ["sample", name] => {
            let block = "Canopy · Btrfs / Android\n".as_bytes().repeat(256);
            let mut bytes = block.repeat((4 << 20) / block.len() + 1);
            bytes.truncate(4 << 20);
            volume
                .import(name, bytes.as_slice(), false)
                .ctx("generate sample")?;
        }
        ["recompress", name] => volume.recompress(name).ctx("recompress")?,
        ["clone-file", name, new] => volume.clone_file(name, new).ctx("reflink")?,
        ["recover-file", key, uuid, name] => {
            volume.recover_one(key, uuid, name).ctx("restore file")?
        }
        ["remove", name] => volume.remove(name)?,
        ["restore", name, uuid] => {
            volume.restore(name, uuid).ctx("restore snapshot")?;
            let v = Volume::open(volume.top, None, false)?;
            v.cleanup_private()?;
            return Ok(Some(v.status(ACTIVE)?));
        }
        ["send", version, key, uuid, parent @ ..] => {
            volume.send_stream(version, key, uuid, parent, &mut io::stdout().lock())?;
            return Ok(None);
        }
        ["export", id, name] => {
            let mut input = volume.file(id, name)?;
            let mut out = io::stdout().lock();
            io::copy(&mut input, &mut out)?;
            out.flush()?;
            return Ok(None);
        }
        _ => return Err(invalid("unsupported command or argument count")),
    }
    Ok(Some(volume.status(ACTIVE)?))
}
#[cfg(feature = "lkl")]
fn run(args: &[&str], _input: &mut dyn Read) -> Result<Option<Value>> {
    let ["vault", path, cmd @ ..] = args else {
        return Err(invalid("vault IMAGE COMMAND"));
    };
    #[cfg(feature = "embedded")]
    if cmd == ["init"] {
        seed::provision(std::path::Path::new(path)).ctx("provision private image")?;
    }
    lkl::mounted(std::path::Path::new(path), cmd, |top| {
        if cmd == ["init"] {
            layout(&top).ctx("initialize")?;
        }
        let v = Volume::open(top, None, false).ctx("verify image layout")?;
        v.cleanup_private().ctx("check pending operations")?;
        op(v, cmd, _input)
    })
}
#[cfg(not(feature = "lkl"))]
fn run(args: &[&str], _input: &mut dyn Read) -> Result<Option<Value>> {
    #[cfg(all(feature = "guest", not(feature = "embedded")))]
    if let [
        "avd-branch",
        stage @ ("prepare" | "return" | "verify" | "retry"),
    ] = args
    {
        return avd_branch::check(stage).map(Some);
    }
    #[cfg(feature = "guest")]
    if args == ["avd-measure"] {
        return lab::android_sample().map(Some);
    }
    #[cfg(all(feature = "recovery", not(feature = "embedded")))]
    if let ["recovery", cmd @ ..] = args {
        return recovery::run_at("/mnt/canopy", "/data", cmd, |_| {}).map(Some);
    }
    if let ["data", cmd @ ..] = args {
        return live::manage(cmd);
    }
    #[cfg(feature = "embedded")]
    if let ["kernel", cmd @ ..] = args {
        return lab::persistent(cmd, _input);
    }
    #[cfg(all(
        feature = "recovery-lab",
        target_os = "android",
        not(feature = "embedded")
    ))]
    if args == ["recovery-lab"] {
        return recovery_device::lab_image().map(Some);
    }
    if args == ["device-lab"] {
        return lab::device().map(Some);
    }
    #[cfg(all(feature = "embedded", target_os = "android"))]
    if args == ["capacity"] {
        return capacity::read().map(Some);
    }
    if args != ["probe"] {
        return Err(invalid("expected probe"));
    }
    let mounts = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
    let fs = mounts
        .lines()
        .map(|s| s.split_whitespace().collect::<Vec<_>>())
        .find(|p| p.len() > 2 && p[1] == "/data")
        .map(|p| p[2].to_owned())
        .unwrap_or_else(|| "unknown".to_owned());
    let driver = std::fs::read_to_string("/proc/filesystems")
        .ok()
        .map(|s| {
            s.lines()
                .any(|l| l.split_whitespace().last() == Some("btrfs"))
        })
        .or_else(|| {
            std::fs::metadata("/sys/fs/btrfs/features")
                .ok()
                .filter(|m| m.is_dir())
                .map(|_| true)
        });
    Ok(Some(serde_json::json!({"fs":fs,"btrfs":driver})))
}
fn main() {
    #[cfg(all(
        feature = "preboot-lab",
        target_os = "linux",
        not(any(feature = "guest", feature = "embedded", feature = "lkl"))
    ))]
    if cfg!(feature = "preboot-lab") {
        preboot::entry();
    }
    #[cfg(all(feature = "guest", not(feature = "lkl")))]
    if std::process::id() == 1 {
        lab::init();
    }
    match dispatch() {
        Ok(Some(output)) => println!("{output}"),
        Ok(None) => {}
        Err(error) => {
            eprintln!("Canopy: {error}");
            std::process::exit(1);
        }
    }
}

fn dispatch() -> Result<Option<Value>> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(all(
        feature = "dual-controller",
        target_os = "android",
        not(any(feature = "lkl", feature = "embedded", feature = "guest"))
    ))]
    if cfg!(feature = "dual-controller") {
        return dual::command(&args.iter().map(String::as_str).collect::<Vec<_>>());
    }
    #[cfg(feature = "local-recovery")]
    if cfg!(feature = "local-recovery") {
        return local_recovery::command(&args.iter().map(String::as_str).collect::<Vec<_>>())
            .map(Some);
    }
    #[cfg(all(
        feature = "ufs-lab",
        target_os = "android",
        not(any(feature = "lkl", feature = "embedded", feature = "guest"))
    ))]
    if cfg!(feature = "ufs-lab") {
        return match args
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .as_slice()
        {
            ["native", cmd] => ufs::native_case(cmd).map(Some),
            ["cut-dirty"] => ufs::run().map(Some),
            ["probe-local"] => ufs::local(None).map(Some),
            ["hold-local", boot] => ufs::local(Some(
                boot.parse::<u32>()
                    .map_err(|_| invalid("expected boot counter"))?,
            ))
            .map(Some),
            _ => Err(invalid(
                "expected native OP, cut-dirty, probe-local or hold-local BOOT_COUNT",
            )),
        };
    }
    #[cfg(all(feature = "startup", not(any(feature = "lkl", feature = "embedded"))))]
    if !cfg!(any(feature = "guest", feature = "recovery-lab")) {
        return startup::command(&args.iter().map(String::as_str).collect::<Vec<_>>());
    }
    #[cfg(all(feature = "recovery", not(feature = "lkl"), not(feature = "embedded")))]
    if !cfg!(any(feature = "guest", feature = "recovery-lab")) {
        // The dedicated recovery artifact has no app transport or device lab.
        // Never consume stdin as commands in this build.
        let raw: Vec<_> = args.iter().map(String::as_str).collect();
        let cmd = raw.strip_prefix(&["recovery"]).unwrap_or(&raw);
        return recovery::command(cmd);
    }
    let mut input = io::stdin().lock();
    if args == ["request"] {
        // No user strings pass through a shell. The first bounded line is a JSON
        // array, with an optional length-delimited file body following the LF.
        let mut bytes = Vec::new();
        (&mut input).take(4096).read_until(b'\n', &mut bytes)?;
        if bytes.last() != Some(&b'\n') {
            return Err(invalid("truncated request"));
        }
        args = serde_json::from_slice(&bytes).map_err(|_| invalid("request format"))?;
        #[cfg(not(feature = "lkl"))]
        if !matches!(args.first().map(String::as_str), Some("kernel" | "data")) {
            return err(libc::EPERM);
        }
    }
    let borrowed: Vec<_> = args.iter().map(String::as_str).collect();
    run(&borrowed, &mut input)
}
