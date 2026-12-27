// SPDX-License-Identifier: GPL-2.0-only
//! Parse only the read-only, fixed-profile kernel counters. Nothing in this
//! file can authorize a resize, create a mapping or start a reboot.
use crate::split::{BLOCK, GIB, Layout, SECTION, SIZE};
use serde_json::{Value, json};

pub const SOURCE: &str = "/proc/canopy_capacity";
const LAST: usize = 903;
const LIMIT: usize = 32 * 1024;
const MAX_BOOT_NS: u64 = 1_800_000_000_000;
const MAIN: u64 = 478107;
const FLAGS_ERROR: u64 = 0x4000 | 0x1000 | 0x0800 | 0x10 | 0x08;

fn num(s: &str) -> Option<u64> {
    if s.is_empty() || s.len() > 20 || !s.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

pub fn parse(raw: &str) -> Option<Value> {
    if raw.len() > LIMIT || !raw.ends_with('\n') {
        return None;
    }
    let mut lines = raw.lines();
    let mut header = lines.next()?.split_ascii_whitespace();
    if header.next()? != "canopy-observe-v1" {
        return None;
    }
    let ts = num(header.next()?)?;
    let mount = num(header.next()?)?;
    let elapsed = num(header.next()?)?;
    let flags = num(header.next()?)?;
    let valid = num(header.next()?)?;
    let remaining = num(header.next()?)?;
    if header.next().is_some()
        || ts == 0
        || mount <= ts
        || mount > MAX_BOOT_NS
        || elapsed > 10_000_000_000
        || flags > u32::MAX as u64
        || valid == 0
        || valid.checked_add(remaining)? >= MAIN * 512
    {
        return None;
    }
    let mut rows = Vec::with_capacity(LAST + 1);
    let (mut prev_segments, mut prev_used, mut prev_blocks) = (0u64, 0u64, 0u64);
    for n in 0..=LAST {
        let mut f = lines.next()?.split_ascii_whitespace();
        if num(f.next()?)? != n as u64 {
            return None;
        }
        let used = num(f.next()?)?;
        let blocks = num(f.next()?)?;
        let plan = Layout::new(n as u64)?;
        let segments = (SIZE - plan.projected_f2fs()) / SECTION;
        let more = used.checked_sub(prev_used)?;
        let diff = blocks.checked_sub(prev_blocks)?;
        if f.next().is_some()
            || more > segments - prev_segments
            || diff < more
            || diff > more * 512
            || blocks > valid
        {
            return None;
        }
        rows.push([used, blocks * BLOCK]);
        (prev_segments, prev_used, prev_blocks) = (segments, used, blocks);
    }
    if lines.next().is_some() {
        return None;
    }
    Some(json!({"kind":"observation-only","step":GIB,"ufsNs":ts,
        "mountNs":mount,"scanNs":elapsed,"cleanUnmount":flags&1!=0,
        "needsReview":flags&FLAGS_ERROR!=0,"flags":flags,"rows":rows}))
}

pub fn read() -> std::io::Result<Value> {
    use std::io::{self, Read};
    let mut s = String::new();
    std::fs::File::open(SOURCE)?
        .take((LIMIT + 1) as u64)
        .read_to_string(&mut s)?;
    parse(&s).ok_or_else(|| io::Error::other("unmatched boot measurement"))
}

#[test]
fn reject_out_of_order_excess_and_incomplete_counts() {
    let mut s = "canopy-observe-v1 200 500 4 193 10000 240000000\n".to_string();
    for i in 0..=LAST {
        s.push_str(&format!("{i} 0 0\n"));
    }
    let valid = parse(&s).unwrap();
    assert_eq!(valid["rows"].as_array().unwrap().len(), 904);
    assert_eq!(valid["needsReview"], false);
    assert_eq!(
        parse(&s.replacen(" 193 ", " 16 ", 1)).unwrap()["needsReview"],
        true
    );
    for bad in [
        s.replace("200 500", "500 500"),
        s.replace("900 0 0\n", ""),
        s.replace("258 0 0", "258 0 1"),
        s.replace("303 0 0", "303 1 513"),
        s.replace("0 0 0\n1 0 0", "0 1 1\n1 0 0"),
        s.replace("903 0 0", "903 513 512"),
        s.replace(" 10000 ", " 18446744073709551615 "),
        format!("{s}unexpected\n"),
    ] {
        assert!(parse(&bad).is_none());
    }
}
