// SPDX-License-Identifier: GPL-2.0-only
//! Compare built-in symbol metadata, then intersect it with the checked-out
//! branch's ARM64 lists. A quick compatibility check, not a Kleaf ABI report.
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    io::{self, Result},
    path::Path,
};
type Set = BTreeSet<String>;
type Map = BTreeMap<String, Vec<String>>;
fn exports(file: &str) -> Result<Map> {
    let mut seen = Map::new();
    for line in fs::read_to_string(file)?.lines() {
        let parts = line.split_whitespace().collect::<Vec<_>>();
        if parts.len() < 4 || parts[2] != "vmlinux" {
            return Err(io::Error::other("expected vmlinux.symvers"));
        }
        let sig = std::iter::once(&parts[0])
            .chain(&parts[3..])
            .map(|v| v.to_string())
            .collect();
        if seen.insert(parts[1].into(), sig).is_some() {
            return Err(io::Error::other("duplicate symbol"));
        }
    }
    if seen.is_empty() {
        return Err(io::Error::other("empty symbol set"));
    }
    Ok(seen)
}
fn names(path: &Path) -> Result<Set> {
    let raw = fs::read_to_string(path)?;
    Ok(raw
        .lines()
        .map(|s| s.split('#').next().unwrap().trim())
        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
        .map(str::to_owned)
        .collect())
}
fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    let [baseline, candidate, folder] = &args[..] else {
        return Err(io::Error::other(
            "baseline.symvers candidate.symvers gki/aarch64/symbols",
        ));
    };
    let a = exports(baseline)?;
    let b = exports(candidate)?;
    let original: Set = a.keys().cloned().collect();
    let new: Set = b.keys().cloned().collect();
    let changed: Set = original
        .intersection(&new)
        .filter(|s| a[*s] != b[*s])
        .cloned()
        .collect();
    let missing: Set = original.difference(&new).cloned().collect();
    let added: Set = new.difference(&original).cloned().collect();
    let summary = |pool: &Set| -> Value {
        json!({"listed":pool.len(),"in_baseline":pool.intersection(&original).count(),
          "changed":pool.intersection(&changed).count(),"missing":pool.intersection(&missing).count()})
    };
    let mut listed = Set::new();
    let mut by_file = BTreeMap::new();
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if !path.is_file() {
            continue;
        }
        let set = names(&path)?;
        by_file.insert(
            path.file_name().unwrap().to_string_lossy().into_owned(),
            summary(&set),
        );
        listed.extend(set);
    }
    if listed.is_empty() {
        return Err(io::Error::other("empty KMI list"));
    }
    let report = json!({"baseline_exports":a.len(),"candidate_exports":b.len(),
       "missing_count":missing.len(),"changed_count":changed.len(),"added_count":added.len(),
       "arm64_lists_union":summary(&listed),"list_overlaps":by_file,
       "missing":missing,"added":added,"changed":changed});
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}
