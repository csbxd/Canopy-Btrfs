// SPDX-License-Identifier: GPL-2.0-only
//! Restore only the synthetic pair packaged by tests/streams.sh. No code in
//! this file is linked to either app executable.
use super::*;
#[path = "unpack.rs"]
mod unpack;
use std::process::Command;

fn receive(which: &str) -> Result<()> {
    let output = Command::new("/bin/btrfs")
        .env_clear()
        .env("LD_LIBRARY_PATH", "/lib")
        .env("LC_ALL", "C")
        .args(["receive", "-f", which, TOP_DIR])
        .output()?;
    if !output.status.success() {
        return Err(std::io::Error::other(format!(
            "btrfs receive ({}) at {which}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    Ok(())
}

fn test_file(root: &Fd, name: &str) -> Result<Usage> {
    let encoded = format!("f-{}", hex(name.as_bytes()));
    let mut file = root.reader(&encoded)?;
    let info = file.measure()?;
    let unit = "Canopy · Btrfs / Android\n".as_bytes();
    let mut expected = unit.repeat((4 << 20) / unit.len() + 1);
    expected.truncate(4 << 20);
    let mut actual = Vec::new();
    (&mut file).take((4 << 20) + 1).read_to_end(&mut actual)?;
    ensure(actual == expected, "received file contents changed")?;
    Ok(info)
}

pub(super) fn check(top: Fd) -> Result<Value> {
    ensure(top.names(2)?.is_empty(), "receive target is not empty")?;
    let mut header = [0u8; 17];
    fs::File::open("/lab/full")?.read_exact(&mut header)?;
    let version = u32at(&header, 13);
    ensure(
        &header[..13] == b"btrfs-stream\0" && matches!(version, 1 | 2),
        "bad fixture header",
    )?;
    let mut delta = [0u8; 17];
    fs::File::open("/lab/delta")?.read_exact(&mut delta)?;
    ensure(header == delta, "mixed stream versions")?;
    receive("/lab/full")?;
    top.sync_fs()?;
    let names = top.names(2)?;
    ensure(names.len() == 1, "expected one received subvolume")?;
    let base = top.dir(&names[0])?;
    ensure(
        base.info()?.read_only && base.names(4)?.len() == 1,
        "bad base",
    )?;
    let stats = test_file(&base, "构建日志.txt")?;
    receive("/lab/delta")?;
    top.sync_fs()?;
    let pair = top.names(3)?;
    ensure(pair.len() == 2, "missing increment")?;
    let name = pair
        .iter()
        .find(|item| *item != &names[0])
        .ok_or_else(|| bad("no second subvolume"))?;
    let new = top.dir(name)?;
    ensure(
        new.info()?.read_only && new.names(4)?.len() == 2,
        "bad increment",
    )?;
    test_file(&new, "构建日志.txt")?;
    let copy = test_file(&new, "日志副本.txt")?;
    test_file(&base, "构建日志.txt")?;
    ensure(base.names(4)?.len() == 1, "receive modified the base")?;
    if version == 2 {
        ensure(
            stats.methods == 8 && stats.encoded == stats.logical && stats.stored < stats.logical,
            "encoded extent not restored",
        )?;
    }
    let dest = Path::new("/tmp/restored");
    let source = Path::new(TOP_DIR).join(name);
    let (count, total) = unpack::copy_files(&source, dest)?;
    ensure(count == 2 && total == 8 << 20, "bad decoded file count")?;
    ensure(
        unpack::copy_files(&source, dest).is_err(),
        "overwrote existing destination",
    )?;
    let mut reference = Vec::new();
    new.reader(&format!("f-{}", hex("构建日志.txt".as_bytes())))?
        .read_to_end(&mut reference)?;
    for file in ["构建日志.txt", "日志副本.txt"] {
        ensure(
            fs::read(dest.join(file))? == reference,
            "unpacked contents differ",
        )?;
    }
    drop(new);
    drop(base);
    top.sync_fs()?;
    drop(top);
    umount(TOP_DIR)?;
    Ok(json!({"version":version,"base_files":1,"delta_files":2,
        "base_still_unchanged":true,"both_read_only":true,"contents_verified":true,
        "original_names_restored":true,"unpacked_bytes":total,"overwrite_refused":true,
        "payload_bytes_per_file":stats.logical,"base_references":stats.stored,
        "copy_references":copy.stored,"base_methods":stats.methods,
        "full_stream_bytes":fs::metadata("/lab/full")?.len(),
        "incremental_stream_bytes":fs::metadata("/lab/delta")?.len()}))
}
