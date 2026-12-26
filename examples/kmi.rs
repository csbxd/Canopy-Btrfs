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
    parse_exports(&fs::read_to_string(file)?)
}
fn parse_exports(raw: &str) -> Result<Map> {
    let mut seen = Map::new();
    for line in raw.lines() {
        let parts = line.split_whitespace().collect::<Vec<_>>();
        if parts.len() < 4
            || parts[2] != "vmlinux"
            || !parts[0]
                .strip_prefix("0x")
                .is_some_and(|hex| hex.len() == 8 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        {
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
fn zero_crc(table: &Map) -> Set {
    table
        .iter()
        .filter(|(_, sig)| sig[0] == "0x00000000")
        .map(|(name, _)| name.clone())
        .collect()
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
            "baseline.symvers candidate.symvers gki/aarch64/symbols (or - to skip lists)",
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
    // A matching zero may be a failed version generation in both builds.
    // Preserve it in the raw metadata comparison, never count it as verified.
    let zero_a = zero_crc(&a);
    let zero_b = zero_crc(&b);
    let verified = original
        .intersection(&new)
        .filter(|name| {
            !changed.contains(*name) && !zero_a.contains(*name) && !zero_b.contains(*name)
        })
        .count();
    let summary = |pool: &Set| -> Value {
        json!({"listed":pool.len(),"in_baseline":pool.intersection(&original).count(),
          "changed":pool.intersection(&changed).count(),"missing":pool.intersection(&missing).count()})
    };
    let mut listed = Set::new();
    let mut by_file = BTreeMap::new();
    let files = if folder == "-" {
        None
    } else {
        Some(fs::read_dir(folder)?)
    };
    for entry in files.into_iter().flatten() {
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
    if folder != "-" && listed.is_empty() {
        return Err(io::Error::other("empty KMI list"));
    }
    let report = json!({"baseline_exports":a.len(),"candidate_exports":b.len(),
       "missing_count":missing.len(),"changed_count":changed.len(),"added_count":added.len(),
       "baseline_zero_crc":zero_a,"candidate_zero_crc":zero_b,
       "matching_nonzero_records":verified,
       "arm64_lists_union":(!listed.is_empty()).then(||summary(&listed)),"list_overlaps":by_file,
       "missing":missing,"added":added,"changed":changed});
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

#[test]
fn symbol_versions_must_be_present_and_well_formed() {
    let input = "0x00000000\tno_version\tvmlinux\tEXPORT_SYMBOL\n";
    let table = parse_exports(input).unwrap();
    assert_eq!(zero_crc(&table), Set::from(["no_version".into()]));
    assert!(parse_exports(&input.repeat(2)).is_err());
    assert!(parse_exports("0xabcdef0x a vmlinux EXPORT_SYMBOL").is_err());
    assert!(parse_exports("0x00000001 b driver EXPORT_SYMBOL").is_err());
    assert!(parse_exports("0x1234 a vmlinux EXPORT_SYMBOL").is_err());
}
