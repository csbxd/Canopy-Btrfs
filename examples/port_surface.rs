// SPDX-License-Identifier: GPL-2.0-only
//! Mechanical cost evidence only. Read a local upstream git object database;
//! use git apply --check (no --index, no --reject, no work tree changes).
use serde_json::{Value, json};
use std::{
    env,
    io::{Error, Result, Write},
    path::Path,
    process::{Command, Stdio},
};

const SERIES: [(&str, &str, &str); 2] = [
    (
        "v7",
        "5d6919055dec134de3c40167a490f33c74c12581",
        "e85358ef9fba88592cc92fd64e63e372decf6afc",
    ),
    (
        "v8-wip",
        "aebb7274476403040d582c61478df8f4a7bf9cd3",
        "aa4702c499b90b6efd7ba6095a9fc54be54634ec",
    ),
];
fn git(src: &Path) -> Command {
    let mut c = Command::new("git");
    c.current_dir(src)
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("LC_ALL", "C")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE");
    c
}
fn read(src: &Path, args: &[&str]) -> Result<String> {
    let out = git(src).args(args).output()?;
    if !out.status.success() {
        return Err(Error::other("need local git objects for the pinned series"));
    }
    String::from_utf8(out.stdout).map_err(|_| Error::other("invalid diff metadata"))
}
fn dry_run(src: &Path, target: &Path, base: &str, head: &str, path: &str) -> Result<bool> {
    let patch = read(
        src,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            base,
            head,
            "--",
            path,
        ],
    )?;
    let mut child = git(target)
        .args(["apply", "--check", "--whitespace=nowarn", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    let sent = child.stdin.take().unwrap().write_all(patch.as_bytes());
    let done = child.wait_with_output()?;
    sent?;
    if done.status.success() {
        return Ok(true);
    }
    let text = String::from_utf8_lossy(&done.stderr);
    if text.contains("patch does not apply")
        || text.contains("patch failed:")
        || text.contains("already exists in working directory")
    {
        Ok(false)
    } else {
        Err(Error::other(format!("unexpected check result for {path}")))
    }
}
fn audit(src: &Path, target: &Path, name: &str, base: &str, head: &str) -> Result<Value> {
    let count = read(src, &["rev-list", "--count", &format!("{base}..{head}")])?
        .trim()
        .parse::<usize>()
        .map_err(|_| Error::other("commit count unavailable"))?;
    let paths = read(
        src,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--name-status",
            base,
            head,
        ],
    )?;
    let numbers = read(
        src,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--numstat",
            base,
            head,
        ],
    )?;
    let mut stats = std::collections::BTreeMap::new();
    let mut additions = 0u64;
    let mut removals = 0u64;
    for line in numbers.lines() {
        let f: Vec<_> = line.split('\t').collect();
        let [a, b, p] = f.as_slice() else {
            return Err(Error::other("unexpected diff format"));
        };
        let add = a
            .parse::<u64>()
            .map_err(|_| Error::other("expected text change"))?;
        let del = b
            .parse::<u64>()
            .map_err(|_| Error::other("expected text change"))?;
        additions += add;
        removals += del;
        stats.insert(*p, (add, del));
    }
    let mut files = vec![];
    let (mut clean, mut new, mut missing, mut differs) = (0, 0, 0, 0);
    for line in paths.lines() {
        let (kind, file) = line
            .split_once('\t')
            .ok_or_else(|| Error::other("invalid git path"))?;
        if Path::new(file)
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
            || !matches!(kind, "M" | "A")
        {
            return Err(Error::other("unexpected change type"));
        }
        let (add, del) = stats
            .remove(file)
            .ok_or_else(|| Error::other("file set changed"))?;
        let check = if kind == "M" && !target.join(file).is_file() {
            missing += 1;
            "missing_path"
        } else if dry_run(src, target, base, head, file)? {
            if kind == "A" {
                new += 1;
                "new_path"
            } else {
                clean += 1;
                "matches_context"
            }
        } else {
            differs += 1;
            "different_context"
        };
        files.push(json!({"path":file,"change":kind,"added":add,"deleted":del,"status":check}));
    }
    if !stats.is_empty() || count != 43 {
        return Err(Error::other("incomplete series"));
    }
    Ok(
        json!({"series":name,"base":base,"head":head,"commits":count,"files":files.len(),
        "additions":additions,"deletions":removals,"clean_existing":clean,"new":new,
        "path_missing":missing,"context_changed":differs,"details":files}),
    )
}
fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [source, tree] = args.as_slice() else {
        return Err(Error::other(
            "port_surface LOCAL_UPSTREAM_GIT OEM_5_10_SOURCE",
        ));
    };
    let (source, tree) = (
        Path::new(source).canonicalize()?,
        Path::new(tree).canonicalize()?,
    );
    let make = std::fs::read_to_string(tree.join("Makefile"))?;
    if !["VERSION = 5", "PATCHLEVEL = 10", "SUBLEVEL = 276"]
        .iter()
        .all(|l| make.lines().any(|s| s == *l))
        || !tree.join("fs/btrfs/super.c").is_file()
    {
        return Err(Error::other(
            "expected the matching 5.10.276 kernel at the tree root",
        ));
    }
    if let Ok(prefix) = read(&tree, &["rev-parse", "--show-prefix"])
        && !prefix.trim().is_empty()
    {
        return Err(Error::other(
            "run against a source root, not a git subdirectory",
        ));
    }
    let items = SERIES
        .iter()
        .map(|(n, b, h)| audit(&source, &tree, n, b, h))
        .collect::<Result<Vec<_>>>()?;
    let results = json!({"target":"RMX3701 5.10.276","schema":1,"read_only":true,"series":items,
        "basis":"per-file aggregate diff, git apply --check; no code applied, compiled or tested",
        "limitations":"File paths and context only. Counts cannot establish semantic compatibility or predict days."});
    println!("{}", serde_json::to_string_pretty(&results)?);
    Ok(())
}
