// SPDX-License-Identifier: GPL-2.0-only
//! Stage the changes from a reviewed ACK product on an older sibling ACK.
//! The caller checks the source, common ancestor and complete post-images.
//! This executable never writes to the input trees or to a device.
use std::{
    collections::BTreeSet,
    env, fs,
    io::{self, Result, Write},
    path::{Component, Path, PathBuf},
    process::Command,
};

fn paths(manifest: &str) -> Result<BTreeSet<PathBuf>> {
    let mut names = BTreeSet::new();
    for line in manifest.lines() {
        let Some((hash, name)) = line.split_once("  ") else {
            return Err(io::Error::other("invalid source manifest"));
        };
        if hash.len() != 64
            || !hash.bytes().all(|c| c.is_ascii_hexdigit())
            || !name.contains('/')
            || name.starts_with('-')
            || !Path::new(name)
                .components()
                .all(|p| matches!(p, Component::Normal(_)))
            || !names.insert(PathBuf::from(name))
        {
            return Err(io::Error::other("invalid or duplicate kernel source path"));
        }
    }
    if names.is_empty() {
        return Err(io::Error::other("no files"));
    }
    Ok(names)
}
fn check_file(path: &Path) -> Result<()> {
    if !path.symlink_metadata()?.is_file() {
        return Err(io::Error::other("expected a regular kernel source file"));
    }
    Ok(())
}
fn main() -> Result<()> {
    let args = env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .collect::<Vec<_>>();
    let [receipts, base, orig, new, dest] = args.as_slice() else {
        return Err(io::Error::other(
            "merge MANIFEST_DIR TARGET_BASE PARENT_BASE PARENT_PREPARED NEW_STAGE",
        ));
    };
    let read = |file: &str| paths(&fs::read_to_string(receipts.join(file))?);
    let all = read("merge.sha256")?;
    let existing = read("parent.sha256")?;
    if !existing.is_subset(&all) || all != read("result.sha256")? {
        return Err(io::Error::other("inconsistent kernel source manifests"));
    }
    fs::create_dir(dest)?;
    for name in all {
        let local = base.join(&name);
        let parent = orig.join(&name);
        let prepared = new.join(&name);
        check_file(&prepared)?;
        let content = if existing.contains(&name) {
            check_file(&local)?;
            check_file(&parent)?;
            // Keep local text in overlapping hunks only at the staging step.
            // adapt.patch supplies the explicit resolutions for these hunks.
            let output = Command::new("git")
                .args(["merge-file", "--ours", "-p"])
                .args([&local, &parent, &prepared])
                .output()?;
            if !output.status.success() {
                return Err(io::Error::other(format!(
                    "merge failed for {}",
                    name.display()
                )));
            }
            output.stdout
        } else {
            if local.try_exists()? || parent.try_exists()? {
                return Err(io::Error::other("new path already exists in an input tree"));
            }
            fs::read(prepared)?
        };
        let target = dest.join(name);
        fs::create_dir_all(target.parent().unwrap())?;
        fs::File::create_new(target)?.write_all(&content)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_wrong_sources_and_repeated_entries() {
        let input = |name: &str| format!("{}  {name}", "0".repeat(64));
        for name in [
            "foo",
            "/root/file",
            "fs/../other",
            "./linux/file",
            "-f/kernel",
        ] {
            assert!(paths(&input(name)).is_err());
        }
        let valid = input("fs/btrfs/file.c");
        assert!(paths(&valid).is_ok());
        assert!(paths(&format!("{valid}\n{valid}")).is_err());
    }
    #[test]
    fn set_of_new_files_is_limited_to_the_driver() {
        let new = paths(include_str!("merge.sha256")).unwrap();
        let old = paths(include_str!("parent.sha256")).unwrap();
        assert_eq!(
            new.difference(&old).cloned().collect::<Vec<_>>(),
            [
                PathBuf::from("fs/btrfs/fscrypt.c"),
                PathBuf::from("fs/btrfs/fscrypt.h")
            ]
        );
    }
}
