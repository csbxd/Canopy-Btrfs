// SPDX-License-Identifier: GPL-2.0-only
mod btrfs;
#[cfg(not(feature = "lkl"))]
mod lab;
#[cfg(feature = "lkl")]
mod lkl;
mod sys;
mod volume;
use crate::{sys::*, volume::*};
use serde_json::Value;
use std::io::{self, Result, Write};

fn op(volume: Volume, args: &[&str]) -> Result<Option<Value>> {
    match args {
        ["status"] | ["init"] => return Ok(Some(volume.status(ACTIVE)?)),
        ["status", id] => return Ok(Some(volume.status(id)?)),
        ["snapshot", label] => {
            volume.save(label).ctx("create read-only snapshot")?;
        }
        ["drop", name, uuid] => volume.delete_snapshot(name, uuid).ctx("delete snapshot")?,
        ["policy", policy] => volume.policy(policy).ctx("set compression")?,
        ["put", name] | ["replace", name] => volume
            .import(name, io::stdin().lock(), args[0] == "replace")
            .ctx("import file")?,
        ["sample", name] => {
            let block = "Canopy · Btrfs / Android\n".as_bytes().repeat(256);
            let mut bytes = block.repeat((4 << 20) / block.len() + 1);
            bytes.truncate(4 << 20);
            volume
                .import(name, bytes.as_slice(), false)
                .ctx("generate sample")?;
        }
        ["remove", name] => volume.remove(name)?,
        ["restore", name, uuid] => {
            volume.restore(name, uuid).ctx("restore snapshot")?;
            let v = Volume::open(volume.top, None, false)?;
            v.cleanup_private()?;
            return Ok(Some(v.status(ACTIVE)?));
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
fn run(args: &[&str]) -> Result<Option<Value>> {
    let ["vault", path, cmd @ ..] = args else {
        return Err(invalid("vault IMAGE COMMAND"));
    };
    lkl::mounted(std::path::Path::new(path), |top| {
        if cmd == ["init"] {
            layout(&top).ctx("initialize")?;
        }
        let v = Volume::open(top, None, false).ctx("verify image layout")?;
        v.cleanup_private().ctx("check pending operations")?;
        op(v, cmd)
    })
}
#[cfg(not(feature = "lkl"))]
fn run(args: &[&str]) -> Result<Option<Value>> {
    if args == ["device-lab"] {
        return lab::device().map(Some);
    }
    if args != ["probe"] {
        return Err(invalid("expected probe"));
    }
    let mounts = std::fs::read_to_string("/proc/self/mounts")?;
    let fs = mounts
        .lines()
        .map(|s| s.split_whitespace().collect::<Vec<_>>())
        .find(|p| p.len() > 2 && p[1] == "/data")
        .map(|p| p[2].to_owned())
        .unwrap_or_else(|| "unknown".to_owned());
    let driver = std::fs::read_to_string("/proc/filesystems").ok().map(|s| {
        s.lines()
            .any(|l| l.split_whitespace().last() == Some("btrfs"))
    });
    Ok(Some(serde_json::json!({"fs":fs,"btrfs":driver})))
}
fn main() {
    #[cfg(feature = "guest")]
    if std::process::id() == 1 {
        lab::init();
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let borrowed = args.iter().map(String::as_str).collect::<Vec<_>>();
    match run(&borrowed) {
        Ok(Some(output)) => println!("{output}"),
        Ok(None) => {}
        Err(error) => {
            eprintln!("Canopy: {error}");
            std::process::exit(1);
        }
    }
}
