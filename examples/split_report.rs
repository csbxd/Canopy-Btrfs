// SPDX-License-Identifier: GPL-2.0-only
//! Generate one offline HTML file from the published read-only sample.
//! No phone access or writes to the source data.
#[path = "split/transfer.rs"]
mod transfer;
use canopy::split::*;
use serde_json::{Value, json};

fn data(d: &Value) -> Option<Value> {
    if d["kind"] != "measured-unsplit-profile-v1"
        || d["profile"] != PROFILE
        || d["systemData"] != "f2fs"
        || d["startSectors512"] != START / 512
        || d["userdataSectors512"] != SIZE / 512
        || d["mapperSectors512"] != SIZE / 512
        || d["superblockGeometry"]["sectionBytes"] != SECTION
        || d["superblockGeometry"]["blockCount"] != SIZE / BLOCK
        || d["superblockGeometry"]["copies"] != 2
        || d["superblockGeometry"]["remainderBlocks"] != SIZE / BLOCK % 512
        || d["partitionWrites"] != false
        || d["reboots"] != 0
    {
        return None;
    }
    let fs = &d["statfs"];
    let mut plan = preview(
        fs["unit"].as_u64()?,
        fs["blocks"].as_u64()?,
        fs["free"].as_u64()?,
        fs["available"].as_u64()?,
    )?;
    let sample = &d["segmentSample"];
    if sample["atomic"] != false
        || sample["granularityGiB"] != 1
        || sample["segmentsRead"] != 478107
        || sample["omitted"] != "unchanged counts from previous step"
    {
        return None;
    }
    let ranges = sample["ranges"].as_array()?;
    let total = sample["validBlocks"].as_u64()?;
    let rows = plan["rows"].as_array_mut()?;
    let max = (rows.len() - 1) as u64;
    if max == 0
        || max != d["preview"]["maxGiB"].as_u64()?
        || ranges.first()?["btrfsGiB"] != 0
        || ranges.last()?["btrfsGiB"] != max
    {
        return None;
    }
    let mut i = 0;
    let mut occupied = 0;
    let mut valid = 0;
    let mut first = None;
    let mut previous_sections = 0;
    for (k, row) in rows.iter_mut().enumerate() {
        let n = k as u64;
        let sections = (SIZE - Layout::new(n)?.projected_f2fs()) / SECTION;
        if let Some(r) = ranges.get(i)
            && r["btrfsGiB"].as_u64()? == n
        {
            let next_valid = r["validBlocks"].as_u64()?;
            let next_occupied = r["nonempty"].as_u64()?;
            let extra = next_occupied.checked_sub(occupied)?;
            let blocks = next_valid.checked_sub(valid)?;
            if r["sections"] != sections
                || extra > sections - previous_sections
                || blocks < extra
                || blocks > extra * 512
                || next_valid > total
            {
                return None;
            }
            occupied = next_occupied;
            valid = next_valid;
            previous_sections = sections;
            i += 1;
        }
        if first.is_none() && valid > 0 {
            first = Some(n);
        }
        row.as_array_mut()?
            .extend([json!(sections), json!(occupied), json!(valid * BLOCK)]);
    }
    if i != ranges.len() {
        return None;
    }
    plan["firstOccupied"] = json!(first);
    plan["proof"] = transfer::verify(max);
    Some(plan)
}

fn snapshot() -> Value {
    serde_json::from_str(include_str!("../evidence/device/rmx3701-split.json")).unwrap()
}

fn main() {
    let report = data(&snapshot()).expect("unmatched or inconsistent evidence");
    let template = include_str!("split/planner.html");
    assert_eq!(template.matches("/*CAPACITY_DATA*/").count(), 1);
    println!(
        "{}",
        template.replace(
            "/*CAPACITY_DATA*/",
            &report.to_string().replace('<', "\\u003c")
        )
    );
}

#[test]
fn live_breakpoints_are_backed_by_validated_segments() {
    let d = snapshot();
    let r = data(&d).unwrap();
    assert_eq!(r["rows"][256][0], 730005061632u64);
    assert_eq!(r["rows"][256][2], 131073);
    assert_eq!(r["rows"][464][4], 0);
    assert_eq!(r["firstOccupied"], 465);
    assert_eq!(r["rows"][465][4], 208u64 << 20);
    assert_eq!(r["rows"][512][4], 432u64 << 20);
    assert_eq!(r["rows"][883][4], 558074 * BLOCK);
}
#[test]
fn reject_corrupt_or_misaligned_samples() {
    for (pointer, wrong) in [
        ("/segmentSample/ranges/1/sections", json!(512)),
        ("/segmentSample/ranges/1/validBlocks", json!(512)),
        ("/segmentSample/ranges/2/btrfsGiB", json!(1)),
        ("/segmentSample/ranges/6/nonempty", json!(0)),
        ("/mapperSectors512", json!(0)),
        ("/systemData", json!("btrfs")),
        ("/statfs/blocks", json!(u64::MAX)),
    ] {
        let mut d = snapshot();
        *d.pointer_mut(pointer).unwrap() = wrong;
        assert!(data(&d).is_none(), "{pointer}");
    }
}
