// SPDX-License-Identifier: GPL-2.0-only
//! Cross-check checked-in evidence. These checks are not a substitute for
//! running the kernels and the isolated Android tests.
use serde_json::Value;
use std::{collections::BTreeSet, fs, path::Path};
fn json(file: &str) -> Value {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("evidence")
        .join(file);
    serde_json::from_slice(&fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())))
        .unwrap()
}
#[test]
fn kernel_results_match_declared_scope() {
    let index = json("ack-audit.json");
    let mut versions = BTreeSet::new();
    for entry in index.as_array().unwrap() {
        let name = entry["branch"].as_str().unwrap();
        if name == "android-mainline" {
            continue;
        }
        assert!(versions.insert(name));
        assert_eq!(entry["btrfs_matches"]["fscrypt"]["count"], 0);
        let d = json(&format!("qemu/{name}.json"));
        assert!(
            d["kernel"]
                .as_str()
                .unwrap()
                .starts_with(entry["version"].as_str().unwrap())
        );
        assert_eq!(d["page_size"], 4096);
        assert_eq!(d["mount"], "/data");
        for key in [
            "live_command_gate",
            "nested_excluded",
            "offline_switch_and_rollback",
            "old_content_preserved",
            "remount_and_delete",
            "writable_clone",
        ] {
            assert_eq!(d[key], true, "{name} {key}");
        }
        assert_eq!(d["readonly_errno"], 30);
        assert_eq!(d["capabilities"]["fscrypt_policy_errno"], 25);
        assert_eq!(d["capabilities"]["project_quota_id_roundtrip"], false);
        assert_eq!(d["capabilities"]["casefold_bit_roundtrip"], false);
        assert_eq!(
            d["capabilities"]["fsverity_enabled"],
            entry["btrfs_matches"]["verity"]["count"].as_u64().unwrap() > 0
        );
        assert_eq!(
            d["live_delete_by_id"],
            entry["btrfs_matches"]["destroy_id"]["count"]
                .as_u64()
                .unwrap()
                > 0
        );
        assert_eq!(
            json(&format!("build/{name}.json"))["config"]["BTRFS_FS"],
            "y"
        );
        for (file, dm) in [
            (format!("layer/{name}.json"), false),
            (format!("metadata/{name}-layer.json"), true),
        ] {
            let l = json(&file);
            assert_eq!(l["kernel"], d["kernel"]);
            assert_eq!(l["new_and_old_versions_verified"], true);
            assert_eq!(l["synthetic_fscrypt_v2_domains"], 2);
            assert_eq!(l["hardware_wrapped_key_tested"], false);
            assert_eq!(l["dm_default_key_tested"], dm);
        }
    }
    assert_eq!(versions.len(), 9);
}
#[test]
fn lab_does_not_claim_production_compatibility() {
    for file in [
        "experimental/upstream-v7.json",
        "experimental/ack17.json",
        "experimental/next.json",
        "experimental/ack17-api.json",
        "metadata/ack17-api-native.json",
        "metadata/ack17-native.json",
        "metadata/next-native.json",
    ] {
        let row = json(file);
        assert_eq!(row["wrapped_key_tested"], false);
        assert_eq!(row["hardware_inline_tested"], false);
        assert_eq!(row["standard_v2_roundtrip"], true);
        assert_eq!(row["key_lifecycle_verified"], true);
        assert_eq!(row["android_iv_ino_lblk_64_accepted"], false);
        assert_eq!(row["android_iv_ino_lblk_64_errno"], 22);
        assert_eq!(row["read_only_errno"], 30);
        assert_eq!(row["snapshot_after_remount"], true);
        let ctrl = &row["additional_controls"];
        assert_eq!(ctrl["reflink_same_policy"], true);
        let ack17 = row["kernel"].as_str().unwrap().starts_with("6.18.");
        assert_eq!(ctrl["verity_enable_measure_reopen"], ack17);
        if !ack17 {
            assert_eq!(ctrl["verity_errno"], 95);
        }
        let details = &row["encrypted_file"];
        assert_eq!(details["logical"], 4 << 20);
        assert_eq!(details["encoded"], details["logical"]);
        assert_eq!(details["extents"], details["encrypted_extents"]);
        assert_eq!(details["methods"], 8);
    }
}
#[test]
fn two_engines_and_both_payloads_are_represented() {
    let data = json("device/compression.json");
    let rows = data.as_array().unwrap();
    assert_eq!(rows.len(), 16);
    for name in ["corpus.txt", "corpus.gz"] {
        for mode in ["none", "zstd", "zlib", "lzo"] {
            let pair = rows
                .iter()
                .filter(|r| r["name"] == name && r["policy"] == mode)
                .collect::<Vec<_>>();
            assert_eq!(pair.len(), 2);
            assert_ne!(pair[0]["engine"], pair[1]["engine"]);
            for k in [
                "bytes",
                "encoded",
                "stored",
                "methods",
                "source_sha256",
                "verified",
            ] {
                assert_eq!(pair[0][k], pair[1][k])
            }
            assert_eq!(pair[0]["verified"], true);
        }
    }
}

#[test]
fn page_and_disk_geometry_are_independent() {
    for version in ["android15-6.6", "android16-6.12", "android17-6.18"] {
        let output = json(&format!("geometry/{version}-16k.json"));
        let cases = output.as_array().unwrap();
        assert_eq!(cases.len(), 2);
        for (i, case) in cases.iter().enumerate() {
            assert_eq!(case["direct"]["page_size"], 16384);
            assert_eq!(case["direct"]["offline_switch_and_rollback"], true);
            assert_eq!(case["dm_layer"]["dm_default_key_tested"], true);
            assert_eq!(case["dm_layer"]["new_and_old_versions_verified"], true);
            let sector = case["sector_bytes"].as_u64().unwrap();
            assert_eq!(sector, [4096, 16384][i]);
            if i == 1 {
                assert_eq!(case["direct"]["btrfs_sector_size"], sector);
            }
            assert_eq!(
                case["subpage_experimental_warning"],
                i == 0 && version != "android17-6.18"
            );
            let zstd = case["direct"]["compression"]
                .as_array()
                .unwrap()
                .iter()
                .find(|m| m["method"] == "zstd")
                .unwrap();
            assert_eq!(zstd["stored"], 32 * sector);
        }
    }
    for case in json("geometry/negative.json").as_array().unwrap() {
        assert_eq!(case["page_bytes"], 4096);
        assert_eq!(case["sector_bytes"], 16384);
        assert_eq!(case["mounted"], false);
        assert_eq!(case["errno"], 22);
    }
}
