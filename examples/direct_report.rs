// SPDX-License-Identifier: GPL-2.0-only
//! Self-contained, recalculable engineering estimate. No phone or network.
use serde_json::{Value, json};
use std::{
    env,
    fs::File,
    io::{Error, Result, Write},
};

fn model() -> Result<Value> {
    let ack: Value = serde_json::from_str(include_str!("../evidence/direct/ack-interfaces.json"))?;
    let rom: Value = serde_json::from_str(include_str!("../evidence/direct/rmx3701.json"))?;
    let port: Value = serde_json::from_str(include_str!("../evidence/direct/port-surface.json"))?;
    let effort: Value = serde_json::from_str(include_str!("../docs/direct-effort.json"))?;
    if rom["direct_data_observed"] != false || ack["branches"].as_array().map(Vec::len) != Some(23)
    {
        return Err(Error::other(
            "new observation set requires editorial review",
        ));
    }
    let mut summaries = port["series"].clone();
    for row in summaries.as_array_mut().unwrap() {
        row.as_object_mut().unwrap().remove("details");
    }
    Ok(json!({"ack":ack["branches"],"rom":rom,"port":summaries,"effort":effort}))
}
fn render() -> Result<String> {
    let data = serde_json::to_string(&model()?)?
        .replace('&', "\\u0026")
        .replace('<', "\\u003c")
        .replace('>', "\\u003e");
    Ok(include_str!("../docs/direct.html.in").replacen("@@DIRECT@@", &data, 1))
}
fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [out] = args.as_slice() else {
        return Err(Error::other("direct_report NEW_HTML_FILE"));
    };
    let content = render()?;
    let mut f = File::create_new(out)?;
    f.write_all(content.as_bytes())?;
    f.sync_all()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cost_totals_have_no_overlap() {
        let d = model().unwrap();
        let e = &d["effort"];
        let work = e["work"].as_array().unwrap();
        let stages = e["estimates"].as_array().unwrap();
        assert_eq!((work.len(), stages.len()), (8, 3));
        for (i, pair) in [[5, 10], [80, 175], [135, 295]].iter().enumerate() {
            let end = stages[i]["subtotal"].as_u64().unwrap() as usize;
            let actual = ["low", "high"].map(|k| {
                work[..end]
                    .iter()
                    .map(|s| s[k].as_u64().unwrap())
                    .sum::<u64>()
            });
            assert_eq!(actual, *pair);
        }
        assert_eq!(e["illustrative_day_rate"], 2000);
        assert_eq!(work[1]["low"], 45);
        assert_eq!(work[1]["high"], 100);
        assert!(!render().unwrap().contains("@@DIRECT@@"));
    }
    #[test]
    fn checked_sources_and_device_observations() {
        let d = model().unwrap();
        let rows = d["ack"].as_array().unwrap();
        let pinned: Value =
            serde_json::from_str(include_str!("../tools/direct-refs.json")).unwrap();
        assert_eq!(pinned.as_object().unwrap().len(), 23);
        let mut names = std::collections::BTreeSet::new();
        for row in rows {
            let br = row["branch"].as_str().unwrap();
            assert!(names.insert(br));
            assert_eq!(pinned[br], row["commit"]);
            for field in ["EXT4_FS", "F2FS_FS", "FS_ENCRYPTION", "FS_VERITY"] {
                assert_eq!(row["arm64_gki_defconfig"][field], "y");
            }
            assert_eq!(row["arm64_gki_defconfig"]["BTRFS_FS"], "not selected");
            for field in [
                "fscrypt_registration",
                "inlinecrypt_option",
                "verity_registration",
            ] {
                for driver in ["ext4", "f2fs"] {
                    assert!(row[driver][field].as_u64().is_some_and(|n| n > 0));
                }
            }
            assert!(row["btrfs"]["fscrypt_registration"].is_null());
            assert!(row["btrfs"]["inlinecrypt_option"].is_null());
            assert_eq!(row["btrfs_registration_or_policy_marker_in_tree"], false);
            let version = row["kernel"].as_str().unwrap();
            assert_eq!(
                row["btrfs"]["verity_registration"].is_null(),
                version.starts_with("5.4.") || version.starts_with("5.10.")
            );
        }
        let rom = &d["rom"];
        assert_eq!(rom["physical_node"], "sda14");
        assert_eq!(rom["bytes"], 1_004_885_045_248u64);
        assert_eq!(rom["source_covers_partition"], true);
        assert_eq!(rom["views_agree"], true);
        assert_eq!(rom["fstab"]["f2fs"], 1);
        assert_eq!(rom["fstab"]["btrfs"], 0);
        for role in ["init", "vold", "system_server", "zygote64"] {
            let v = &rom["system_views"][role];
            assert_eq!(*v, rom["system_views"]["init"]);
            assert_eq!(v["filesystem"], "f2fs");
            assert_eq!(v["statfs_magic"], "f2f52010");
        }
    }
    #[test]
    fn mechanical_diff_stats_are_independent_of_labour_estimates() {
        let data: Value =
            serde_json::from_str(include_str!("../evidence/direct/port-surface.json")).unwrap();
        for s in data["series"].as_array().unwrap() {
            assert_eq!(s["commits"], 43);
            let details = s["details"].as_array().unwrap();
            assert_eq!(s["files"], details.len());
            for (name, status) in [
                ("clean_existing", "matches_context"),
                ("new", "new_path"),
                ("path_missing", "missing_path"),
                ("context_changed", "different_context"),
            ] {
                assert_eq!(
                    s[name],
                    details.iter().filter(|r| r["status"] == status).count()
                );
            }
            assert_eq!(s["new"], 2);
            assert_eq!(s["clean_existing"], 3);
            for (name, column) in [("additions", "added"), ("deletions", "deleted")] {
                assert_eq!(
                    s[name],
                    details
                        .iter()
                        .map(|r| r[column].as_u64().unwrap())
                        .sum::<u64>()
                );
            }
        }
    }
}
