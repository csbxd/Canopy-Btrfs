// SPDX-License-Identifier: GPL-2.0-only
//! Local, offline RMX3701 developer image builder. It has no device,
//! flashing, signing or partition API. Never patch or unpack user files
//! onto the host. Keep the complete original initramfs as a byte prefix.
#[path = "../native/src/preboot/sparse.rs"]
mod sparse;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    env,
    fs::{self, File, OpenOptions},
    io::{Error, Read, Result, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const PROFILE: &str = "5.10.276-android12-9-o-ds";
const IMAGE_HASH: &str = "b83ad6f5d9920e36b8a6abe6fdbb70ee138dc899ea56f9d476549f60c8a54a5b";
const COMMAND: &str = "rdinit=/canopy-preboot";
const MAX_CPIO: usize = 16 << 20;
const WORKER: &str = "canopy-preboot";
const SEED: &str = "canopy-lab/volume.sparse";
const STAGE: &str = "canopy-lab/round";
const ALIGN: usize = 4096;
fn require(ok: bool, note: &'static str) -> Result<()> {
    if ok { Ok(()) } else { Err(Error::other(note)) }
}
fn new_file(path: &Path) -> Result<File> {
    OpenOptions::new()
        .create_new(true)
        .mode(0o600)
        .write(true)
        .read(true)
        .open(path)
}
fn regular(path: &Path, max: usize) -> Result<Vec<u8>> {
    require(
        fs::symlink_metadata(path)?.is_file(),
        "only regular input files are supported",
    )?;
    let f = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let m = f.metadata()?;
    require(
        m.is_file() && m.len() > 0 && m.len() <= max as u64,
        "expected bounded regular input",
    )?;
    let mut data = Vec::new();
    f.take(max as u64 + 1).read_to_end(&mut data)?;
    require(data.len() == m.len() as usize, "input changed")?;
    Ok(data)
}
fn pipe(mut cmd: Command, data: &[u8], limit: usize) -> Result<Vec<u8>> {
    let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut output = Vec::new();
    let result = std::thread::scope(|scope| -> Result<()> {
        let writer = scope.spawn(move || stdin.write_all(data));
        let read = stdout.take(limit as u64 + 1).read_to_end(&mut output);
        writer
            .join()
            .map_err(|_| Error::other("input pipe failed"))??;
        read?;
        Ok(())
    });
    let status = child.wait()?;
    result?;
    require(
        status.success() && output.len() <= limit,
        "input conversion failed or exceeded bound",
    )?;
    Ok(output)
}
fn digest(data: &[u8]) -> Result<String> {
    let r = pipe(Command::new("sha256sum"), data, 128)?;
    let s = std::str::from_utf8(&r)
        .ok()
        .and_then(|x| x.split_whitespace().next())
        .ok_or_else(|| Error::other("missing digest"))?;
    require(
        s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()),
        "unexpected digest",
    )?;
    Ok(s.to_owned())
}
fn lz4(data: &[u8], decode: bool) -> Result<Vec<u8>> {
    let mut cmd = Command::new("lz4");
    if decode {
        cmd.args(["-qdc"]);
    } else {
        cmd.args(["-q", "-l", "-c"]);
    }
    pipe(cmd, data, MAX_CPIO)
}

#[derive(Clone, Debug)]
struct Entry<'a> {
    mode: usize,
    major: usize,
    minor: usize,
    data: &'a [u8],
}
fn take<'a>(s: &'a [u8], at: &mut usize, n: usize) -> Result<&'a [u8]> {
    let end = at
        .checked_add(n)
        .ok_or_else(|| Error::other("CPIO length overflow"))?;
    let slice = s
        .get(*at..end)
        .ok_or_else(|| Error::other("truncated CPIO"))?;
    *at = end;
    Ok(slice)
}
fn pad(s: &[u8], at: &mut usize) -> Result<()> {
    let extra = at.next_multiple_of(4) - *at;
    require(
        take(s, at, extra)?.iter().all(|&b| b == 0),
        "unexpected CPIO padding",
    )
}
fn archive(s: &[u8]) -> Result<BTreeMap<&str, Entry<'_>>> {
    let mut entries = BTreeMap::new();
    let mut pos = 0;
    loop {
        let h = take(s, &mut pos, 110)?;
        require(&h[..6] == b"070701", "expected newc CPIO")?;
        let mut w = [0; 13];
        for (field, bytes) in w.iter_mut().zip(h[6..].as_chunks::<8>().0) {
            require(
                bytes.iter().all(u8::is_ascii_hexdigit),
                "invalid CPIO number",
            )?;
            *field = usize::from_str_radix(std::str::from_utf8(bytes).unwrap(), 16)
                .map_err(|_| Error::other("invalid CPIO number"))?;
        }
        let [
            _,
            mode,
            uid,
            gid,
            links,
            _,
            size,
            _,
            _,
            major,
            minor,
            namelen,
            check,
        ] = w;
        require(
            uid == 0 && gid == 0 && check == 0 && (2..=512).contains(&namelen),
            "unexpected archive ownership or name length",
        )?;
        let raw = take(s, &mut pos, namelen)?
            .strip_suffix(&[0])
            .ok_or_else(|| Error::other("unterminated CPIO path"))?;
        let name = std::str::from_utf8(raw).map_err(|_| Error::other("invalid CPIO name"))?;
        require(
            !name.chars().any(char::is_control)
                && name.split('/').all(|part| !matches!(part, "" | "." | "..")),
            "noncanonical CPIO name",
        )?;
        pad(s, &mut pos)?;
        let data = take(s, &mut pos, size)?;
        pad(s, &mut pos)?;
        if name == "TRAILER!!!" {
            require(
                size == 0 && s[pos..].iter().all(|&b| b == 0) && s.len().is_multiple_of(4),
                "extra archive members after trailer",
            )?;
            return Ok(entries);
        }
        require(
            match mode & 0o170000 {
                0o100000 => links == 1 && major == 0 && minor == 0,
                0o040000 => size == 0 && major == 0 && minor == 0,
                0o020000 => size == 0 && links == 1 && name == "dev/null",
                _ => false,
            },
            "unsupported archive member",
        )?;
        require(
            entries.len() < 256
                && entries
                    .insert(
                        name,
                        Entry {
                            mode,
                            major,
                            minor,
                            data,
                        },
                    )
                    .is_none(),
            "duplicate or excessive CPIO entries",
        )?;
    }
}
fn inspect(base: &[u8], extra: &[u8], dir: &Path) -> Result<Value> {
    let old = archive(base)?;
    let added = archive(extra)?;
    require(
        old.get("init").is_some_and(|m| {
            m.mode & 0o170000 == 0o100000 && m.mode & 0o111 != 0 && !m.data.is_empty()
        }) && old
            .get("dev")
            .is_some_and(|m| m.mode & 0o170000 == 0o040000),
        "expected a pretested ramdisk with /init and /dev",
    )?;
    require(
        added.len() == 5
            && !added.keys().any(|n| old.contains_key(*n))
            && !old
                .keys()
                .any(|n| n.starts_with("canopy-lab/") || n.starts_with("canopy-preboot/")),
        "overlay collision",
    )?;
    for (name, mode) in [
        ("dev/null", 0o020666),
        ("canopy-lab", 0o040700),
        (STAGE, 0o100400),
        (SEED, 0o100400),
        (WORKER, 0o100700),
    ] {
        require(
            added.get(name).is_some_and(|e| e.mode == mode),
            "unexpected overlay entry or permissions",
        )?;
    }
    require(
        (added["dev/null"].major, added["dev/null"].minor) == (1, 3),
        "wrong null device",
    )?;
    let worker = digest(added[WORKER].data)?;
    let evidence: Value =
        serde_json::from_str(include_str!("../evidence/device/rmx3701-startup.json"))?;
    require(
        evidence["runs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|run| run["worker_sha256"] == worker),
        "unrecognized lab worker",
    )?;
    let round = std::str::from_utf8(added[STAGE].data)
        .ok()
        .and_then(|s| s.strip_suffix('\n'))
        .ok_or_else(|| Error::other("invalid round"))?;
    require(
        matches!(
            round,
            "seed"
                | "recover"
                | "return"
                | "confirm"
                | "final"
                | "cut-before"
                | "cut-rename"
                | "cut-after"
                | "cut-revert"
                | "cut-reverted"
                | "cut-mount"
                | "cut-trial"
                | "cut-accept"
                | "cut-accepted"
                | "cut-receipt"
                | "reopen"
                | "cut-dirty"
        ),
        "unknown round",
    )?;
    if matches!(round, "cut-receipt" | "cut-dirty" | "reopen") {
        require(
            evidence["runs"][11]["worker_sha256"] == worker,
            "round needs the startup release worker",
        )?;
    }
    let temp = dir.join("scratch.raw");
    let file = new_file(&temp)?;
    fs::remove_file(&temp)?;
    sparse::unpack(added[SEED].data, &file)?;
    Ok(
        json!({"base_entries":old.len(),"additional_entries":added.len(),"worker_sha256":worker,"round":round,"input_sha256":digest(added[SEED].data)?}),
    )
}
fn verify_image(out: &[u8], kernel: &[u8], packed: &[u8]) -> Result<()> {
    require(
        out.len() >= ALIGN && &out[..8] == b"ANDROID!",
        "not an Android boot image",
    )?;
    let word = |n: usize| u32::from_le_bytes(out[n..n + 4].try_into().unwrap()) as usize;
    let start = (ALIGN + kernel.len()).next_multiple_of(ALIGN);
    let end = start + packed.len();
    require(
        out.len() == end.next_multiple_of(ALIGN)
            && word(8) == kernel.len()
            && word(12) == packed.len()
            && word(16) == (12 << 25 | 26 << 4 | 11)
            && word(20) == 1584
            && word(40) == 4
            && out[24..40].iter().all(|&v| v == 0)
            && out[44..].starts_with(COMMAND.as_bytes())
            && out[44 + COMMAND.len()..ALIGN].iter().all(|&v| v == 0),
        "unexpected v4 development header",
    )?;
    require(
        &out[ALIGN..ALIGN + kernel.len()] == kernel
            && &out[start..end] == packed
            && out[ALIGN + kernel.len()..start]
                .iter()
                .chain(&out[end..])
                .all(|&b| b == 0),
        "kernel or ramdisk changed during packaging",
    )
}
struct Work(PathBuf);
impl Drop for Work {
    fn drop(&mut self) {
        for n in ["Image", "ramdisk.lz4", "developer.img", "verified"] {
            let _ = fs::remove_file(self.0.join(n));
        }
        let _ = fs::remove_dir(&self.0);
    }
}
fn main() -> Result<()> {
    let args: Vec<PathBuf> = env::args_os().skip(1).map(PathBuf::from).collect();
    let [kernel, ramdisk, overlay, out] = args.as_slice() else {
        return Err(Error::other(
            "rmx_ram TESTED_IMAGE ORIGINAL_LZ4 EXTRA_CPIO NEW_OUTPUT",
        ));
    };
    require(
        !out.try_exists()? && !out.is_symlink(),
        "output must be new",
    )?;
    let image = regular(kernel, 64 << 20)?;
    require(
        image.get(56..60) == Some(b"ARMd") && digest(&image)? == IMAGE_HASH,
        "expected the tested RMX3701 kernel",
    )?;
    let compressed = regular(ramdisk, MAX_CPIO)?;
    require(
        compressed.starts_with(&[2, 33, 76, 24]),
        "expected a legacy LZ4 ramdisk",
    )?;
    let mut prefix = lz4(&compressed, true)?;
    let extra = regular(overlay, MAX_CPIO)?;
    let dir = out
        .parent()
        .unwrap_or(Path::new("."))
        .join(format!(".canopy-ram-{}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&dir)?;
    let work = Work(dir);
    let mut receipt = inspect(&prefix, &extra, &work.0)?;
    require(
        prefix.len() + extra.len() <= MAX_CPIO,
        "combined ramdisk too large",
    )?;
    prefix.extend_from_slice(&extra);
    let combined = lz4(&prefix, false)?;
    require(lz4(&combined, true)? == prefix, "ramdisk round trip failed")?;
    let k = work.0.join("Image");
    let r = work.0.join("ramdisk.lz4");
    new_file(&k)?.write_all(&image)?;
    new_file(&r)?.write_all(&combined)?;
    let built = work.0.join("developer.img");
    let program = env::var_os("MKBOOTIMG").unwrap_or_else(|| "mkbootimg".into());
    // Match the observed *boot header* values of the test product. Do not
    // interpret these fields as the version of the running Android framework.
    let mut mkboot = if Path::new(&program).extension().is_some_and(|s| s == "py") {
        let mut python = Command::new("python3");
        python.arg(program);
        python
    } else {
        Command::new(program)
    };
    let ok = mkboot
        .arg("--kernel")
        .arg(&k)
        .arg("--ramdisk")
        .arg(&r)
        .args([
            "--cmdline",
            COMMAND,
            "--header_version",
            "4",
            "--os_version",
            "12.0.0",
            "--os_patch_level",
            "2026-11-01",
            "--output",
        ])
        .arg(&built)
        .status()?;
    require(ok.success(), "AOSP mkbootimg failed")?;
    let data = regular(&built, 80 << 20)?;
    verify_image(&data, &image, &combined)?;
    let ready = work.0.join("verified");
    let mut file = new_file(&ready)?;
    file.write_all(&data)?;
    file.sync_all()?;
    fs::hard_link(ready, out)?;
    receipt["kernel"] = json!(PROFILE);
    receipt["image_bytes"] = json!(data.len());
    receipt["ram_only"] = json!(true);
    println!("{receipt}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn entry(n: &str, mode: u32, d: &[u8]) -> Vec<u8> {
        let mut v = b"070701".to_vec();
        for field in [
            1,
            mode,
            0,
            0,
            1,
            0,
            d.len() as u32,
            0,
            0,
            0,
            0,
            n.len() as u32 + 1,
            0,
        ] {
            v.extend_from_slice(format!("{field:08x}").as_bytes());
        }
        v.extend_from_slice(n.as_bytes());
        v.push(0);
        v.resize(v.len().next_multiple_of(4), 0);
        v.extend_from_slice(d);
        v.resize(v.len().next_multiple_of(4), 0);
        v
    }
    #[test]
    fn allow_only_canonical_newc_members() {
        let trailer = entry("TRAILER!!!", 0, &[]);
        let init = entry("init", 0o100755, b"ELF");
        let valid = [init.clone(), trailer.clone()].concat();
        assert_eq!(archive(&valid).unwrap()["init"].data, b"ELF");
        for n in 0..valid.len() {
            assert!(archive(&valid[..n]).is_err());
        }
        for path in ["/init", "a/../init", "a//init", "./init", "init\0", ""] {
            assert!(archive(&[entry(path, 0o100755, b"x"), trailer.clone()].concat()).is_err());
        }
        assert!(archive(&[entry("init", 0o120777, b"other"), trailer.clone()].concat()).is_err());
        assert!(archive(&[init.clone(), valid.clone()].concat()).is_err());
        assert!(archive(&[valid.clone(), valid].concat()).is_err());
    }
    #[test]
    fn v4_readback_checks_every_region() {
        let mut data = vec![0; 3 * ALIGN];
        data[..8].copy_from_slice(b"ANDROID!");
        for (n, w) in [
            (8, 3u32),
            (12, 1),
            (16, 12 << 25 | 26 << 4 | 11),
            (20, 1584),
            (40, 4),
        ] {
            data[n..n + 4].copy_from_slice(&w.to_le_bytes());
        }
        data[44..44 + COMMAND.len()].copy_from_slice(COMMAND.as_bytes());
        data[ALIGN..ALIGN + 3].copy_from_slice(b"abc");
        data[2 * ALIGN] = 42;
        assert!(verify_image(&data, b"abc", &[42]).is_ok());
        for n in [
            0,
            8,
            12,
            16,
            20,
            24,
            40,
            44,
            1580,
            4095,
            ALIGN,
            ALIGN + 5,
            2 * ALIGN,
            3 * ALIGN - 1,
        ] {
            data[n] ^= 1;
            assert!(verify_image(&data, b"abc", &[42]).is_err());
            data[n] ^= 1;
        }
    }
}
