// SPDX-License-Identifier: GPL-2.0-only
//! Three-way adaptation of a pinned public fscrypt series to a fresh ACK tree.
//! Writes only an overlay in a new directory. All source changes are checked
//! against per-file SHA-256 manifests before they reach an experiment build.
use std::{
    env, fs,
    io::{self, Result, Write},
    path::{Component, Path},
    process::Command,
};

fn git(repo: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()?;
    if !out.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&out.stderr).into_owned(),
        ));
    }
    Ok(out.stdout)
}
fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    if args.len() != 4 {
        return Err(io::Error::other(
            "prepare PROFILE ACK SERIES_GIT NEW_OVERLAY",
        ));
    }
    let (base, head, extra) = match &args[0][..] {
        "ack17" => (
            "5d6919055dec134de3c40167a490f33c74c12581",
            "e85358ef9fba88592cc92fd64e63e372decf6afc",
            false,
        ),
        "next" => (
            "aebb7274476403040d582c61478df8f4a7bf9cd3",
            "aa4702c499b90b6efd7ba6095a9fc54be54634ec",
            true,
        ),
        _ => return Err(io::Error::other("expected ack17 or next")),
    };
    let ack = Path::new(&args[1]);
    let series = Path::new(&args[2]);
    let dest = Path::new(&args[3]);
    if !ack.join("fs/btrfs/Kconfig").is_file() {
        return Err(io::Error::other("missing ACK source"));
    }
    let tree = git(series, &["rev-parse", &format!("{head}~43")])?;
    if tree.trim_ascii() != base.as_bytes() {
        return Err(io::Error::other("upstream series mismatch"));
    }
    fs::create_dir(dest)?;
    let input = git(
        series,
        &["diff", "--no-renames", "--name-status", base, head],
    )?;
    let list = std::str::from_utf8(&input).map_err(io::Error::other)?;
    let old = dest.join(".upstream-before");
    let new = dest.join(".upstream-after");
    for row in list.lines() {
        let (kind, f) = row
            .split_once('\t')
            .ok_or_else(|| io::Error::other("unknown diff record"))?;
        if !Path::new(f)
            .components()
            .all(|p| matches!(p, Component::Normal(_)))
        {
            return Err(io::Error::other("invalid upstream path"));
        }
        let android = ack.join(f);
        let out = dest.join(f);
        fs::create_dir_all(out.parent().unwrap())?;
        let updated = git(series, &["show", &format!("{head}:{f}")])?;
        let merged = match kind {
            "A" if !android.exists() => updated,
            "M" => {
                let original = git(series, &["show", &format!("{base}:{f}")])?;
                if fs::read(&android)? == original {
                    updated
                } else {
                    fs::write(&old, original)?;
                    fs::write(&new, updated)?;
                    // ACK wins ambiguous hunks in this intermediate buffer ONLY.
                    // Reviewed deltas and exact post-image hashes are mandatory.
                    let result = Command::new("git")
                        .args(["merge-file", "--ours", "-p"])
                        .arg(&android)
                        .arg(&old)
                        .arg(&new)
                        .output()?;
                    if !result.status.success() {
                        return Err(io::Error::other(format!("merge failed for {f}")));
                    }
                    result.stdout
                }
            }
            _ => return Err(io::Error::other(format!("unexpected diff at {f}"))),
        };
        fs::File::create_new(out)?.write_all(&merged)?;
    }
    for temp in [old, new] {
        if temp.exists() {
            fs::remove_file(temp)?;
        }
    }
    let mut dm = vec!["drivers/md/dm-default-key.c"];
    if extra {
        dm.push("drivers/md/dm-inlinecrypt.c");
    }
    fs::create_dir_all(dest.join("drivers/md"))?;
    for f in dm {
        if !dest.join(f).exists() {
            fs::copy(ack.join(f), dest.join(f))?;
        }
    }
    Ok(())
}
