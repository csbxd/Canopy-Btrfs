// SPDX-License-Identifier: GPL-2.0-only
//! Read-only, source-level comparison. No kernel patch, disk or Android device.
//! The official release lines, LTS siblings and mainline are pinned separately.
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{Error, Result, Write},
    path::Path,
    process::{Command, Stdio},
};

fn require(ok: bool, message: &str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(Error::other(message.to_string()))
    }
}
fn get(cache: &Path, id: &str, rel: &str, online: bool) -> Result<()> {
    let target = cache.join(id).join(rel);
    if target.is_file() {
        return Ok(());
    }
    require(
        online,
        "missing source, use --fetch or supply the pinned cache",
    )?;
    let packed = rel == "btrfs.tar.gz";
    let root = "https://android.googlesource.com/kernel/common";
    let url = if packed {
        format!("{root}/+archive/{id}/fs/btrfs.tar.gz")
    } else {
        format!("{root}/+/{id}/{rel}?format=TEXT")
    };
    let out = Command::new("curl")
        .args([
            "-q",
            "-fsSL",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--retry",
            "3",
            "--retry-all-errors",
            "--max-time",
            "90",
            "--connect-timeout",
            "15",
            &url,
        ])
        .output()?;
    require(
        out.status.success() && !out.stdout.is_empty(),
        &format!("could not read {url}"),
    )?;
    fs::create_dir_all(target.parent().unwrap())?;
    if packed {
        fs::File::create_new(target)?.write_all(&out.stdout)?;
    } else {
        let mut base = Command::new("base64")
            .arg("-d")
            .stdin(Stdio::piped())
            .stdout(Stdio::from(fs::File::create_new(&target)?))
            .spawn()?;
        let sent = base.stdin.take().unwrap().write_all(&out.stdout);
        let done = base.wait()?;
        if sent.is_err() || !done.success() {
            fs::remove_file(target)?;
            return Err(Error::other("invalid Gitiles response"));
        }
    }
    Ok(())
}
fn tar(path: &Path, one: bool) -> Result<String> {
    let mut run = Command::new("tar");
    run.arg("-xzOf").arg(path);
    if one {
        run.arg("super.c");
    }
    let out = run.output()?;
    require(
        out.status.success() && !out.stdout.is_empty(),
        "invalid Btrfs source archive",
    )?;
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}
fn line(source: &str, term: &str) -> Option<usize> {
    source
        .lines()
        .position(|s| s.split_whitespace().collect::<String>().contains(term))
        .map(|n| n + 1)
}
fn markers(source: &str) -> Value {
    json!({"fscrypt_registration":line(source,"->s_cop=&").or_else(||line(source,"fscrypt_set_ops(")),
           "verity_registration":line(source,"->s_vop=&").or_else(||line(source,"fsverity_set_ops(")),
           "inlinecrypt_option":line(source,"\"inlinecrypt\"")})
}
fn cfg(source: &str, option: &str) -> String {
    let term = format!("CONFIG_{option}=");
    source
        .lines()
        .find_map(|s| s.strip_prefix(&term))
        .unwrap_or("not selected")
        .to_owned()
}
fn sample(root: &Path, branch: &str, id: &str, online: bool) -> Result<Value> {
    require(
        id.len() == 40 && id.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid pin",
    )?;
    for rel in [
        "Makefile",
        "arch/arm64/configs/gki_defconfig",
        "btrfs.tar.gz",
        "fs/ext4/super.c",
        "fs/f2fs/super.c",
    ] {
        get(root, id, rel, online)?;
    }
    let dir = root.join(id);
    let make = fs::read_to_string(dir.join("Makefile"))?;
    let mut version = vec![];
    for key in ["VERSION", "PATCHLEVEL", "SUBLEVEL"] {
        let field = make
            .lines()
            .find_map(|s| {
                let (k, v) = s.split_once('=')?;
                (k.trim() == key).then(|| v.trim())
            })
            .ok_or_else(|| Error::other("bad kernel Makefile"))?;
        require(field.parse::<u32>().is_ok(), "bad kernel version")?;
        version.push(field);
    }
    let config = fs::read_to_string(dir.join("arch/arm64/configs/gki_defconfig"))?;
    let ext4 = fs::read_to_string(dir.join("fs/ext4/super.c"))?;
    let f2fs = fs::read_to_string(dir.join("fs/f2fs/super.c"))?;
    let tree = dir.join("btrfs.tar.gz");
    let btrfs = tar(&tree, true)?;
    let every = tar(&tree, false)?;
    for (name, src) in [("ext4", &ext4), ("f2fs", &f2fs), ("btrfs", &btrfs)] {
        require(
            src.len() > 4096 && src.contains(name),
            "missing superblock code",
        )?;
    }
    let extra = every.contains("fscrypt_operations")
        || every.contains("fscrypt_set_ops(")
        || every.contains("->s_cop")
        || every.contains("FS_IOC_SET_ENCRYPTION_POLICY");
    let mut gki = json!({});
    for key in [
        "EXT4_FS",
        "F2FS_FS",
        "BTRFS_FS",
        "FS_ENCRYPTION",
        "FS_VERITY",
        "FS_ENCRYPTION_INLINE_CRYPT",
    ] {
        gki[key] = json!(cfg(&config, key));
    }
    Ok(
        json!({"branch":branch,"commit":id,"kernel":version.join("."),"arm64_gki_defconfig":gki,
          "ext4":markers(&ext4),"f2fs":markers(&f2fs),"btrfs":markers(&btrfs),
          "btrfs_registration_or_policy_marker_in_tree":extra}),
    )
}
fn main() -> Result<()> {
    let mut args: Vec<String> = env::args().skip(1).collect();
    let online = args.first().is_some_and(|a| a == "--fetch");
    if online {
        args.remove(0);
    }
    let [root] = args.as_slice() else {
        return Err(Error::other("ack_interfaces [--fetch] SOURCE_CACHE"));
    };
    let pins: std::collections::BTreeMap<String, String> =
        serde_json::from_str(include_str!("../tools/direct-refs.json"))?;
    let mut items = vec![];
    for (key, id) in pins {
        items.push(sample(Path::new(root), &key, &id, online)?);
    }
    items.sort_by_key(|v| {
        let k = v["branch"].as_str().unwrap();
        let n = |index| {
            v["kernel"]
                .as_str()
                .unwrap()
                .split('.')
                .nth(index)
                .unwrap()
                .parse::<u32>()
                .unwrap()
        };
        (
            k[7..9].parse().unwrap_or(99u32),
            n(0),
            n(1),
            k.ends_with("-lts"),
        )
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({"schema":1,"type":"source inspection only",
        "line_references":"fs/<driver>/super.c, 1-based; null means the specified marker was not found",
        "device_support_certified":false,"branches":items}))?
    );
    Ok(())
}
#[test]
fn names_and_generic_kconfig_do_not_imply_fs_support() {
    let none = markers("CONFIG_FS_ENCRYPTION=y\nstruct fscrypt_str n;\n");
    assert!(none["fscrypt_registration"].is_null());
    let complete = markers("sb->s_cop = &f_ops;\n sb->s_vop = &ver;\n{foo,\"inlinecrypt\"}");
    assert_eq!(complete["fscrypt_registration"], 1);
    assert_eq!(complete["verity_registration"], 2);
    assert_eq!(complete["inlinecrypt_option"], 3);
}
