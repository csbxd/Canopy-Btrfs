// SPDX-License-Identifier: GPL-2.0-only
//! Host-only conversion of bounded synthetic images. Output must be new.
#[path = "../native/src/preboot/sparse.rs"]
mod sparse;
use serde_json::Value;
use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{Error, Read, Result, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::Path,
};

fn require(ok: bool) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(Error::other("truncated or inconsistent ramdisk handoff"))
    }
}
fn output(dst: &Path) -> Result<File> {
    OpenOptions::new()
        .create_new(true)
        .read(true)
        .write(true)
        .mode(0o600)
        .open(dst)
}
fn length(header: &Value) -> Result<usize> {
    let len = header["output_bytes"].as_u64().unwrap_or(0) as usize;
    require(
        header["schema"] == "canopy-rdinit-1"
            && header["android_data_mounted_before"] == false
            && header["disk_bytes"] == sparse::SIZE
            && header["sector_bytes"] == sparse::PAGE
            && header["scope"] == "private tmpfs loop"
            && header["result"]["loop_released"] == true
            && header["result"].get("error").is_none()
            && (28..=sparse::ROOM).contains(&len),
    )?;
    Ok(len)
}
fn report(input: &[u8]) -> Result<(Value, Vec<u8>)> {
    require(input.len() == sparse::ROOM + sparse::PAGE)?;
    let end = input[..sparse::PAGE]
        .iter()
        .position(|&b| b == 0)
        .ok_or_else(|| Error::other("missing terminator"))?;
    let header: Value = serde_json::from_slice(&input[..end])?;
    let limit = sparse::PAGE + length(&header)?;
    require(
        input[end..sparse::PAGE]
            .iter()
            .chain(&input[limit..])
            .all(|&b| b == 0),
    )?;
    Ok((header, input[sparse::PAGE..limit].to_vec()))
}
fn serial(input: &str) -> Result<(Value, Vec<u8>)> {
    let mut header = None;
    let mut data = Vec::new();
    let mut done = false;
    let mut next = 0;
    for line in input.lines() {
        if let Some(s) = line.strip_prefix("HANDOFF_CLEAR ") {
            require(header.is_none())?;
            let v = serde_json::from_str(s)?;
            data.resize(length(&v)?, 0);
            header = Some(v);
        } else if let Some(s) = line.strip_prefix("PAGE ") {
            let (off, hex) = s
                .split_once(' ')
                .ok_or_else(|| Error::other("expected offset"))?;
            let at = off
                .parse::<usize>()
                .map_err(|_| Error::other("bad offset"))?;
            require(
                !done
                    && at >= next
                    && at < data.len()
                    && hex.len() >= 2
                    && hex.len() <= 256
                    && hex.len() % 2 == 0
                    && hex.is_ascii()
                    && at + hex.len() / 2 <= data.len(),
            )?;
            for i in (0..hex.len()).step_by(2) {
                data[at + i / 2] = u8::from_str_radix(&hex[i..i + 2], 16)
                    .map_err(|_| Error::other("invalid hex"))?;
            }
            require(data[at] != 0 && data[at + hex.len() / 2 - 1] != 0)?;
            next = at + 128;
        } else if line == "HANDOFF_DONE" {
            require(!done && header.is_some())?;
            done = true;
        }
    }
    require(done)?;
    Ok((header.ok_or_else(|| Error::other("missing handoff"))?, data))
}
fn collect(mut input: File, dir: &Path, uart: bool) -> Result<()> {
    require(input.metadata()?.len() <= 48 << 20)?;
    let (header, bytes) = if uart {
        let mut text = String::new();
        input.read_to_string(&mut text)?;
        serial(&text)?
    } else {
        let mut buf = Vec::new();
        input.read_to_end(&mut buf)?;
        report(&buf)?
    };
    fs::DirBuilder::new().mode(0o700).create(dir)?;
    let disk = output(&dir.join("check.raw"))?;
    sparse::unpack(&bytes, &disk)?;
    disk.sync_all()?;
    let mut handoff = output(&dir.join("handoff.sparse"))?;
    handoff.write_all(&bytes)?;
    handoff.sync_all()?;
    let mut record = output(&dir.join("record.json"))?;
    writeln!(record, "{}", serde_json::to_string_pretty(&header)?)?;
    record.sync_all()?;
    println!("{header}");
    Ok(())
}
fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [op, src, dst] = args.as_slice() else {
        return Err(Error::other(
            "ram_image pack|unpack|serial|report SRC NEW_DST",
        ));
    };
    let input = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(src)?;
    if !input.metadata()?.is_file() {
        return Err(Error::other("expected regular input file"));
    }
    let dest = Path::new(dst);
    if op == "pack" {
        let bytes = sparse::pack(&input)?;
        let mut out = output(dest)?;
        out.write_all(&bytes)?;
        out.sync_all()
    } else if op == "unpack" {
        let mut bytes = Vec::new();
        input
            .take(sparse::ROOM as u64 + 1)
            .read_to_end(&mut bytes)?;
        let out = output(dest)?;
        sparse::unpack(&bytes, &out)?;
        out.sync_all()
    } else if op == "report" || op == "serial" {
        collect(input, dest, op == "serial")
    } else {
        Err(Error::other("expected pack, unpack, report or serial"))
    }
}

#[test]
fn reject_bad_handoffs_before_creating_a_directory() {
    let header = serde_json::json!({"schema":"canopy-rdinit-1","android_data_mounted_before":false,"disk_bytes":sparse::SIZE,"sector_bytes":4096,"scope":"private tmpfs loop","output_bytes":28,"result":{"loop_released":true}});
    let start = format!("HANDOFF_CLEAR {header}\nPAGE 0 0102\n");
    assert!(serial(&start).is_err());
    for s in [
        "PAGE 0 aa",
        "PAGE 27 ffff",
        "PAGE 28 bb",
        "PAGE 100000 aa",
        "PAGE 0 a",
        "HANDOFF_DONE",
    ] {
        assert!(serial(&format!("{start}{s}\nHANDOFF_DONE\n")).is_err());
    }
    let mut bytes = vec![0u8; 8 << 20];
    let json = header.to_string();
    bytes[..json.len()].copy_from_slice(json.as_bytes());
    bytes[4096..4098].copy_from_slice(&[1, 2]);
    assert_eq!(
        serial(&format!("{start}HANDOFF_DONE\n")).unwrap(),
        report(&bytes).unwrap()
    );
    assert!(report(&bytes[..4097]).is_err());
    bytes[2076] = 1;
    assert!(report(&bytes).is_err());
}
