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
    assert!(versions.remove("android-mainline"));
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

#[test]
fn stable_dwarf_pair_has_complete_versions_and_layout_evidence() {
    let symbols = json("experimental/dwarf-symbols.json");
    assert_eq!(symbols["baseline_exports"], 17_341);
    assert_eq!(
        symbols["matching_nonzero_records"],
        symbols["baseline_exports"]
    );
    assert_eq!(symbols["changed_count"], 0);
    assert_eq!(symbols["missing_count"], 0);
    assert_eq!(symbols["added_count"], 8);
    assert_eq!(symbols["arm64_lists_union"]["in_baseline"], 9_664);
    for s in ["baseline_zero_crc", "candidate_zero_crc"] {
        assert!(symbols[s].as_array().unwrap().is_empty());
    }
    let layout = json("experimental/dwarf-layout.json");
    let types = layout.as_object().unwrap();
    assert_eq!(types.len(), 5);
    let mut total = 0;
    for ty in types.values() {
        assert_eq!(ty["before_bytes"], ty["after_bytes"]);
        assert!(
            ty["offset_or_bitfield_changes"]
                .as_object()
                .unwrap()
                .is_empty()
        );
        total += ty["original_fields_checked"].as_u64().unwrap();
    }
    assert_eq!(total, 54);
    let runs = json("experimental/dwarf-runs.json");
    assert_eq!(runs["stable_gendwarfksyms"], true);
    assert_eq!(runs["includes_production_vendor_modules"], false);
    for (profile, policy_errno) in [("base", 25), ("api", 61)] {
        let control = &runs[profile];
        assert_eq!(
            control["direct"]["capabilities"]["fscrypt_policy_errno"],
            policy_errno
        );
        assert_eq!(control["direct"]["offline_switch_and_rollback"], true);
        assert_eq!(control["dm_layer"]["dm_default_key_tested"], true);
        assert_eq!(control["dm_layer"]["new_and_old_versions_verified"], true);
    }
    for (mode, mapped) in [("native", false), ("dm_native", true)] {
        let trial = &runs["api"][mode];
        assert_eq!(trial["dm_default_key_tested"], mapped);
        assert_eq!(trial["snapshot_after_remount"], true);
        assert_eq!(trial["android_iv_ino_lblk_64_accepted"], false);
        assert_eq!(trial["wrapped_key_tested"], false);
        assert_eq!(
            trial["additional_controls"]["verity_enable_measure_reopen"],
            true
        );
    }
    for (name, missing_versions, changes) in [
        ("ack17-symbols", 4, 783),
        ("ack17-api-genksyms", 4, 7160),
        ("next-genksyms", 1, 811),
    ] {
        let data = json(&format!("experimental/{name}.json"));
        assert_eq!(data["changed_count"], changes);
        assert_eq!(data["baseline_zero_crc"], data["candidate_zero_crc"]);
        assert_eq!(
            data["baseline_zero_crc"].as_array().unwrap().len(),
            missing_versions
        );
    }
}

#[test]
fn android_cold_boot_preserves_both_userdata_versions() {
    for (fs, policy) in [
        ("ext4", "v2 modes 1/4 flags 0x2"),
        ("f2fs", "v2 modes 1/4 flags 0xa"),
        ("btrfs", "v2 modes 1/4 flags 0x2"),
    ] {
        let data = json(&format!("android/avd36-{fs}.json"));
        assert_eq!(data["metadata_in_snapshot"], false);
        assert_eq!(data["hardware_wrapped_key_tested"], false);
        let rows = data["runs"].as_array().unwrap();
        assert_eq!(rows.len(), 5);
        let old = &rows[0]["after_sha256"];
        let new = &rows[1]["after_sha256"];
        assert_ne!(old, new);
        assert_eq!(&rows[1]["before_sha256"], old);
        for (i, version) in [(2, new), (3, old), (4, new)] {
            assert_eq!(&rows[i]["before_sha256"], version);
            assert_eq!(&rows[i]["after_sha256"], version);
        }
        for row in rows {
            assert_eq!(row["fs"], fs);
            assert_eq!(row["user0_de_policy"], policy);
            if fs == "btrfs" {
                let n = &row["native_btrfs"];
                let data = &n["sample"];
                assert!(
                    row["mount_options"]
                        .as_str()
                        .unwrap()
                        .split(',')
                        .any(|o| o == "subvol=/@userdata")
                );
                assert_eq!(n["snapshot_sample_sha256"], *old);
                assert_eq!(n["read_only"], true);
                assert_eq!(n["policy"], "zstd");
                assert_eq!(n["dropped"], row["name"] == "final");
                assert_eq!(data["policy_version"], 2);
                assert_eq!(data["methods"], 8);
                assert_eq!(data["encoded"], 4 << 20);
                assert_eq!(data["encrypted_extents"], data["extents"]);
                assert_eq!(data["extents"], 32);
                assert_eq!(data["referenced"], 128 << 10);
            }

            for k in [
                "init_user0",
                "metadata_encryption",
                "selinux_enforcing",
                "file_context_verified",
                "fbe",
                "userdata_dm_mapping",
                "clean_shutdown",
            ] {
                assert_eq!(row[k], true, "{k}");
            }
        }
    }
}

#[test]
fn wrong_android_filesystem_must_be_observed_as_a_failure() {
    let refusal = json("android/avd36-rejected.json");
    assert_eq!(
        refusal["sdk_archive_sha256"],
        json("android/avd36-ext4.json")["sdk_archive_sha256"]
    );
    assert_eq!(refusal["reason"], "init_user0_failed");
    assert_eq!(refusal["test_disk_unchanged"], true);
    assert_eq!(refusal["offline_check_passed"], true);
    assert_eq!(refusal["ext4_probe_accepted"], false);
}

#[test]
fn every_edit_has_an_independent_remount_check() {
    let evidence = json("android/extent-edits.json");
    let mut expected = BTreeSet::from([
        "truncate", "start", "middle", "full", "append", "all", "direct", "bulk",
    ]);
    for run in evidence["cases"].as_array().unwrap() {
        assert!(expected.remove(run["edit_case"].as_str().unwrap()));
        for field in [
            "dm_default_key_tested",
            "snapshot_after_remount",
            "writable_clone",
            "key_lifecycle_verified",
            "standard_v2_roundtrip",
        ] {
            assert_eq!(run[field], true, "{field}");
        }
        assert_eq!(run["read_only_errno"], 30);
        assert_eq!(run["wrapped_key_tested"], false);
    }
    assert!(expected.is_empty());
}

#[test]
fn native_branch_boot_does_not_restore_an_external_disk() {
    let result = json("android/avd36-branch.json");
    assert_eq!(result["host_snapshot"], false);
    assert_eq!(result["disk_files"], 1);
    assert_eq!(result["metadata_in_snapshot"], false);
    assert_eq!(result["hardware_wrapped_key_tested"], false);
    let rows = result["runs"].as_array().unwrap();
    assert_eq!(rows.len(), 5);
    let old = &rows[0]["after_sha256"];
    let current = &rows[1]["after_sha256"];
    let trial = &rows[3]["after_sha256"];
    assert_ne!(old, current);
    assert_ne!(trial, old);
    assert_ne!(trial, current);
    assert_eq!(&rows[1]["before_sha256"], old);
    assert_eq!(&rows[2]["before_sha256"], current);
    assert_eq!(&rows[3]["before_sha256"], old);
    assert_eq!(&rows[4]["before_sha256"], current);
    let selected = |i: usize| &rows[i]["native_btrfs"]["selection"];
    assert_eq!(selected(2)["next_id"], selected(3)["active_id"]);
    assert_eq!(selected(3)["next_id"], selected(4)["active_id"]);
    assert_eq!(selected(2)["active_id"], selected(4)["active_id"]);
    assert_ne!(selected(2)["active_id"], selected(3)["active_id"]);
    assert_eq!(rows[3]["native_btrfs"]["alternate_mount_refused"], true);
    for (i, r) in rows.iter().enumerate() {
        assert_eq!(r["fs"], "btrfs");
        for flag in [
            "fbe",
            "metadata_encryption",
            "init_user0",
            "selinux_enforcing",
            "clean_shutdown",
        ] {
            assert_eq!(r[flag], true, "{flag}");
        }
        assert_eq!(&r["native_btrfs"]["snapshot_sample_sha256"], old);
        let target = if i == 3 {
            "subvol=/@canopy-trial"
        } else {
            "subvol=/@userdata"
        };
        assert!(
            r["mount_options"]
                .as_str()
                .unwrap()
                .split(',')
                .any(|v| v == target)
        );
        if i >= 2 {
            assert_eq!(selected(i)["parent_uuids_verified"], true);
            assert_eq!(selected(i)["snapshot_read_only"], true);
            assert_eq!(selected(i)["versions_checked"], true);
            assert_eq!(selected(i)["snapshot_id"], selected(2)["snapshot_id"]);
        }
    }
}

#[test]
fn native_and_layered_android_desktops_used_the_same_test_kernel() {
    let branch = json("android/desktop-branch.json");
    let f2fs = json("android/desktop-f2fs.json");
    assert_eq!(branch["kernel_sha256"].as_str().unwrap().len(), 64);
    assert_eq!(branch["kernel_sha256"], f2fs["kernel_sha256"]);
    assert_eq!(branch["host_snapshot"], false);
    assert_eq!(branch["disk_files"], 1);
    assert!(f2fs["host_snapshot"].is_string());
    for (kind, data, control) in [
        ("btrfs", &branch, json("android/avd36-branch.json")),
        ("f2fs", &f2fs, json("android/avd36-f2fs.json")),
    ] {
        assert_eq!(data["hardware_wrapped_key_tested"], false);
        assert_eq!(data["full_android_boot_required"], true);
        assert_eq!(data["metadata_in_snapshot"], false);
        let runs = data["runs"].as_array().unwrap();
        assert_eq!(runs.len(), 5);
        for (i, run) in runs.iter().enumerate() {
            assert_eq!(run["fs"], kind);
            for k in [
                "name",
                "before_sha256",
                "after_sha256",
                "user0_de_policy",
                "native_btrfs",
            ] {
                assert_eq!(run[k], control["runs"][i][k], "{k}");
            }
            for field in [
                "fbe",
                "metadata_encryption",
                "userdata_dm_mapping",
                "file_context_verified",
                "init_user0",
                "boot_completed_observed",
                "ce_available_observed",
                "clean_shutdown",
                "selinux_enforcing",
            ] {
                assert_eq!(run[field], true, "{field}");
            }
            let f = &run["framework"];
            assert_eq!(f["launcher"], "com.android.launcher3");
            assert_eq!(f["user0"], "RUNNING_UNLOCKED");
            assert_eq!(f["surfaceflinger"], "running");
            assert_eq!(f["zygote"], "running");
            assert_eq!(f["lock_credential"], false);
        }
    }
}

#[test]
fn paired_extent_updates_are_checked_after_remount() {
    let cases = json("android/extent-edits-v2.json");
    let stress = json("android/repeated-writes.json");
    assert_eq!(stress["kernel_image_sha256"], cases["kernel_image_sha256"]);
    assert_eq!(stress["boots"], 32);
    assert_eq!(stress["vcpus"], 4);
    assert_eq!(stress["scenario"]["edit_case"], "stripes");
    let mut expected = BTreeSet::from([
        "truncate", "start", "middle", "full", "append", "all", "bulk", "direct", "stripes",
    ]);
    for r in cases["cases"].as_array().unwrap() {
        assert!(expected.remove(r["edit_case"].as_str().unwrap()));
        assert_eq!(r["standard_v2_roundtrip"], true);
        assert_eq!(r["read_only_errno"], 30);
        assert_eq!(r["dm_default_key_tested"], true);
        assert_eq!(r["snapshot_after_remount"], true);
        assert_eq!(r["wrapped_key_tested"], false);
        if r["edit_case"] == "stripes" {
            assert_eq!(r, &stress["scenario"]);
        }
    }
    assert!(expected.is_empty());
}

#[test]
fn release_app_private_image_follows_the_system_subvolume() {
    let d = json("android/desktop-app.json");
    assert_eq!(
        d["kernel_sha256"],
        json("android/repeated-writes.json")["kernel_image_sha256"]
    );
    assert_eq!(d["host_snapshot"], false);
    assert_eq!(d["full_android_boot_required"], true);
    let rows = d["runs"].as_array().unwrap();
    assert_eq!(rows.len(), 5);
    let app = |n: usize| &rows[n]["native_btrfs"]["app"];
    for (i, (name, before, after)) in [
        ("first", "Zstd", "Zstd"),
        ("update", "Zstd", "LZO"),
        ("prepare", "LZO", "LZO"),
        ("trial", "Zstd", "Zlib"),
        ("verify", "LZO", "LZO"),
    ]
    .iter()
    .enumerate()
    {
        let r = &rows[i];
        assert_eq!(r["name"], *name);
        assert_eq!(r["fs"], "btrfs");
        assert_eq!(r["framework"]["user0"], "RUNNING_UNLOCKED");
        for k in [
            "clean_shutdown",
            "ce_available_observed",
            "boot_completed_observed",
            "selinux_enforcing",
            "fbe",
            "metadata_encryption",
        ] {
            assert_eq!(r[k], true, "{k}");
        }
        assert_eq!(app(i)["started"], true);
        assert_eq!(app(i)["used_root_in_app"], false);
        assert_eq!(app(i)["private_policy_before"], *before);
        assert_eq!(app(i)["private_policy_after"], *after);
        assert_eq!(app(i)["private_after_sha256"].as_str().unwrap().len(), 64);
    }
    for (a, b) in [(0, 1), (1, 2), (0, 3), (2, 4)] {
        assert_eq!(
            app(a)["private_after_sha256"],
            app(b)["private_before_sha256"]
        );
    }
    assert_ne!(
        app(2)["private_after_sha256"],
        app(3)["private_after_sha256"]
    );
}

#[test]
fn counters_and_snapshot_boundary_across_page_sizes() {
    let data = json("volume-health.json");
    let rows = data.as_array().unwrap();
    assert_eq!(rows.len(), 13);
    let mut branches = BTreeSet::new();
    for row in rows {
        let name = row["branch"].as_str().unwrap();
        assert!(branches.insert(name));
        assert_eq!(
            row["image_sha256"],
            json(&format!("build/{name}.json"))["image_sha256"]
        );
        let h = &row["health"];
        assert_eq!(h["nestedSubvolumes"], 1);
        assert_eq!(h["devices"], 1);
        assert_eq!(h["sectorSize"], 4096);
        assert_eq!(h["nodeSize"], 16384);
        assert!(
            h["deviceErrors"]
                .as_object()
                .unwrap()
                .values()
                .all(|v| v == 0)
        );
        for k in [
            "live_command_gate",
            "nested_excluded",
            "offline_switch_and_rollback",
        ] {
            assert_eq!(row[k], true);
        }
        assert_eq!(row["strict_pass"], row["warning_count"] == 0);
        if row["strict_pass"] == false {
            assert!(name.starts_with("android15-6.6"));
            assert_eq!(
                row["warning_source"],
                "icc_debugfs_client_init / debugfs_create_str"
            );
        }
    }
}
#[test]
fn apk_and_phone_records_match_the_virtual_branch_exercise() {
    let release = json("device/rmx3701-app-v3.json");
    let d = json("android/desktop-app-v3.json");
    let control = json("android/desktop-f2fs-v2.json");
    assert_eq!(d["kernel_sha256"], control["kernel_sha256"]);
    assert_eq!(
        d["kernel_sha256"],
        json("android/repeated-writes.json")["kernel_image_sha256"]
    );
    assert_eq!(release["device"], "RMX3701");
    assert_eq!(release["screen_module_files_unchanged"], 13);
    assert_eq!(release["private_fixture"]["scrub"]["clean"], true);
    let kernel = &release["kernel_image_test"];
    assert_eq!(kernel["scrub"]["clean"], true);
    assert_eq!(kernel["system_fs"], "f2fs");
    assert_eq!(kernel["system_mode_refused"], true);
    assert_eq!(kernel["image_checked_offline"], true);
    assert_eq!(kernel["transfer_sha256_verified"], true);
    assert_eq!(kernel["comparison"]["modified"], 1);
    assert_eq!(kernel["comparison"]["storage"], 1);
    for group in [&d, &control] {
        let runs = group["runs"].as_array().unwrap();
        assert_eq!(runs.len(), 5);
        for r in runs {
            for k in [
                "init_user0",
                "boot_completed_observed",
                "ce_available_observed",
                "clean_shutdown",
                "metadata_encryption",
                "fbe",
                "selinux_enforcing",
            ] {
                assert_eq!(r[k], true, "{k}");
            }
            assert_eq!(r["framework"]["user0"], "RUNNING_UNLOCKED");
        }
    }
    let runs = d["runs"].as_array().unwrap();
    for (i, (from, to)) in [
        ("Zstd", "Zstd"),
        ("Zstd", "LZO"),
        ("LZO", "LZO"),
        ("Zstd", "Zlib"),
        ("LZO", "LZO"),
    ]
    .iter()
    .enumerate()
    {
        let n = &runs[i]["native_btrfs"];
        assert_eq!(n["app"]["apk_sha256"], release["apk_sha256"]);
        assert_eq!(n["app"]["private_policy_before"], *from);
        assert_eq!(n["app"]["private_policy_after"], *to);
        if i != 3 {
            assert_eq!(n["manager_sha256"], kernel["helper_sha256"]);
        }
    }
    for (i, j) in [(0, 1), (1, 2), (0, 3), (2, 4)] {
        let old = &runs[i]["native_btrfs"]["app"]["private_after_sha256"];
        assert_eq!(old.as_str().unwrap().len(), 64);
        assert_eq!(
            *old,
            runs[j]["native_btrfs"]["app"]["private_before_sha256"]
        );
    }
}

#[test]
fn background_user_lifecycle_and_foreground_failure_are_distinct() {
    let controls = json("android/foreground.json");
    assert_eq!(controls.as_array().unwrap().len(), 2);
    for record in controls.as_array().unwrap() {
        assert_eq!(record["background_user10_unlocked"], true);
        assert_eq!(record["foreground_switch_passed"], false);
        assert_eq!(record["zygote_restarted"], true);
        let fs = record["fs"].as_str().unwrap();
        let boots = json(&format!("android/users-{fs}.json"));
        assert_eq!(boots["kernel_sha256"], record["kernel_sha256"]);
        assert_eq!(boots["runs"].as_array().unwrap().len(), 5);
        for (i, boot) in boots["runs"].as_array().unwrap().iter().enumerate() {
            assert_eq!(boot["fs"], fs);
            assert_eq!(boot["framework"]["user0"], "RUNNING_UNLOCKED");
            assert_eq!(boot["clean_shutdown"], true);
            let user = &boot["background_user"];
            assert_eq!(user["created"], i == 0);
            assert_eq!(user["user10"], "RUNNING_UNLOCKED");
            assert_eq!(user["verified_de_and_ce"], true);
            assert_eq!(user["stopped_and_restarted"], true);
            assert_eq!(user["system_server_unchanged"], true);
            assert_eq!(user["policy"], boot["user0_de_policy"]);
        }
    }
}

#[test]
fn android16_f2fs_control_has_matching_userspace_and_kernel_generation() {
    let d = json("android/ack16-f2fs.json");
    let matched = json("android/desktop-f2fs-v2.json");
    assert_eq!(d["sdk_archive_sha256"], matched["sdk_archive_sha256"]);
    assert_eq!(d["full_android_boot_required"], true);
    let runs = d["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 5);
    for (index, row) in runs.iter().enumerate() {
        assert!(row["kernel"].as_str().unwrap().starts_with("6.12.122-"));
        assert_eq!(row["fs"], "f2fs");
        for field in [
            "name",
            "before_sha256",
            "after_sha256",
            "framework",
            "user0_de_policy",
            "boot_completed_observed",
            "ce_available_observed",
            "clean_shutdown",
            "selinux_enforcing",
            "metadata_encryption",
            "fbe",
        ] {
            assert_eq!(row[field], matched["runs"][index][field], "{field}");
        }
    }
}

fn check_app_restore(d: &Value) {
    let reference = json("android/desktop-app-v3.json");
    assert_eq!(d["sdk_archive_sha256"], reference["sdk_archive_sha256"]);
    assert_eq!(d["hardware_wrapped_key_tested"], false);
    assert_eq!(d["host_snapshot"], false);
    assert_eq!(d["physical_hardware_tested"], false);
    assert_eq!(d["metadata_in_snapshot"], false);
    assert_eq!(d["full_android_boot_required"], true);
    assert_eq!(d["disk_files"], 1);
    let runs = d["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 5);
    for (i, run) in runs.iter().enumerate() {
        let r = &reference["runs"][i];
        assert_eq!(run["fs"], "btrfs");
        for k in [
            "name",
            "before_sha256",
            "after_sha256",
            "user0_de_policy",
            "boot_completed_observed",
            "ce_available_observed",
            "framework",
            "clean_shutdown",
            "init_user0",
            "selinux_enforcing",
            "fbe",
            "userdata_dm_mapping",
            "metadata_encryption",
        ] {
            assert_eq!(run[k], r[k], "{k}");
        }
        let n = &run["native_btrfs"];
        let old = &r["native_btrfs"];
        for k in [
            "sample",
            "read_only",
            "snapshot_sample_sha256",
            "selection",
            "alternate_mount_refused",
            "manager_sha256",
        ] {
            assert_eq!(n[k], old[k], "{k}");
        }
        for k in [
            "apk_sha256",
            "private_policy_before",
            "private_policy_after",
            "started",
            "package",
            "sample_bytes",
            "used_root_in_app",
        ] {
            assert_eq!(n["app"][k], old["app"][k], "{k}");
        }
    }
    for (i, j) in [(0, 1), (1, 2), (0, 3), (2, 4)] {
        let after = &runs[i]["native_btrfs"]["app"]["private_after_sha256"];
        assert_eq!(after.as_str().unwrap().len(), 64);
        assert_eq!(
            *after,
            runs[j]["native_btrfs"]["app"]["private_before_sha256"]
        );
    }
}

#[test]
fn native_kernel_round_trip_preserves_both_versions() {
    let result = json("android/roundtrip.json");
    check_app_restore(&result);
    assert_eq!(result["kernel_round_trip"], true);
    assert_eq!(result["same_system_and_vendor"], true);
    assert_eq!(result["hardware_ota_tested"], false);
    let profiles = ["ack15-app", "ack16-app", "desktop-app-v3"];
    let mut seen = BTreeSet::new();
    for (i, index) in [0, 1, 2, 0, 2].into_iter().enumerate() {
        let baseline = json(&format!("android/{}.json", profiles[index]));
        let boot = &result["runs"][i];
        assert_eq!(boot["kernel_sha256"], baseline["kernel_sha256"]);
        assert_eq!(boot["kernel"], baseline["runs"][i]["kernel"]);
        seen.insert(boot["kernel_sha256"].as_str().unwrap());
    }
    assert_eq!(seen.len(), 3);
}

fn check_android_branch_evidence(name: &str, kernel: &str, ctrl: &str) {
    let d = json(&format!("android/{name}-app.json"));
    let control = json(&format!("android/{ctrl}-f2fs.json"));
    assert_ne!(d["kernel_sha256"], control["kernel_sha256"]);
    assert_eq!(d["sdk_archive_sha256"], control["sdk_archive_sha256"]);
    check_app_restore(&d);
    for run in d["runs"].as_array().unwrap() {
        assert!(run["kernel"].as_str().unwrap().starts_with(kernel));
    }
    let edits = json(&format!("android/{name}-edits.json"));
    let repeated = json(&format!("android/{name}-repeated.json"));
    assert_eq!(repeated["boots"], 32);
    assert_eq!(repeated["vcpus"], 4);
    assert_eq!(repeated["kernel_image_sha256"], d["kernel_sha256"]);
    assert_eq!(edits["kernel_image_sha256"], d["kernel_sha256"]);
    let list = edits["cases"].as_array().unwrap();
    assert_eq!(list.len(), 9);
    let mut covered = BTreeSet::new();
    for row in list {
        assert!(covered.insert(row["edit_case"].as_str().unwrap()));
        assert_eq!(row["snapshot_after_remount"], true);
        assert_eq!(row["key_lifecycle_verified"], true);
        assert_eq!(row["read_only_errno"], 30);
        assert_eq!(row["android_iv_ino_lblk_64_accepted"], false);
        assert_eq!(row["wrapped_key_tested"], false);
    }
}

#[test]
fn native_ack16_matches_the_android_storage_checks() {
    check_android_branch_evidence("ack16", "6.12.122-", "ack16");
    let exports = json("android/ack16-symbols.json");
    assert_eq!(exports["matching_nonzero_records"], 18300);
    assert_eq!(exports["changed_count"], 57);
    assert!(
        exports["changed"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s.as_str().unwrap().starts_with("_R"))
    );
    assert_eq!(exports["missing_count"], 0);
    assert_eq!(exports["added_count"], 8);
    for n in ["missing", "changed"] {
        assert_eq!(exports["arm64_lists_union"][n], 0);
    }
    let layout = json("android/ack16-layout.json");
    assert_eq!(layout.as_object().unwrap().len(), 5);
    for row in layout.as_object().unwrap().values() {
        assert_eq!(row["before_bytes"], row["after_bytes"]);
        assert_eq!(
            row["offset_or_bitfield_changes"].as_object().unwrap().len(),
            0
        );
    }
}

#[test]
fn background_ack16_and_layered_ack15() {
    let multi = json("android/ack16-users.json");
    let control = json("android/ack15-f2fs.json");
    assert_eq!(multi["runs"].as_array().unwrap().len(), 5);
    assert_eq!(control["runs"].as_array().unwrap().len(), 5);
    assert_eq!(control["sdk_archive_sha256"], multi["sdk_archive_sha256"]);
    for r in multi["runs"].as_array().unwrap() {
        assert_eq!(r["background_user"]["user10"], "RUNNING_UNLOCKED");
        assert_eq!(r["background_user"]["system_server_unchanged"], true);
        assert_eq!(r["background_user"]["stopped_and_restarted"], true);
        assert_eq!(r["background_user"]["verified_de_and_ce"], true);
        assert_eq!(r["fs"], "btrfs");
        assert_eq!(r["clean_shutdown"], true);
    }
    let original = json("android/ack16-f2fs.json");
    for (i, r) in control["runs"].as_array().unwrap().iter().enumerate() {
        assert!(r["kernel"].as_str().unwrap().starts_with("6.6.165-"));
        for k in [
            "fs",
            "before_sha256",
            "after_sha256",
            "ce_available_observed",
            "boot_completed_observed",
            "clean_shutdown",
            "framework",
            "init_user0",
            "selinux_enforcing",
            "user0_de_policy",
        ] {
            assert_eq!(r[k], original["runs"][i][k], "{k}");
        }
    }
}

#[test]
fn native_ack15_checks_actual_symbols_and_android_boot() {
    check_android_branch_evidence("ack15", "6.6.165-", "ack15");
    let exports = json("android/ack15-symbols.json");
    assert_eq!(exports["baseline_exports"], 16868);
    assert_eq!(exports["matching_nonzero_records"], 16830);
    assert_eq!(exports["changed_count"], 38);
    assert_eq!(exports["missing_count"], 0);
    assert_eq!(exports["added_count"], 8);
    assert_eq!(exports["arm64_lists_union"]["changed"], 22);
    assert_eq!(exports["arm64_lists_union"]["in_baseline"], 9409);
    let layout = json("android/ack15-layout.json");
    assert_eq!(layout.as_object().unwrap().len(), 5);
    for row in layout.as_object().unwrap().values() {
        assert_eq!(row["before_bytes"], row["after_bytes"]);
        assert_eq!(
            row["offset_or_bitfield_changes"].as_object().unwrap().len(),
            0
        );
    }
}

fn check_legacy_f2fs(branch: &str, experiment: &str) -> Value {
    let index = json("ack-audit.json");
    let entry = index
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["branch"] == branch)
        .unwrap();
    let trial = json(&format!("android/{branch}-{experiment}.json"));
    let build = &trial["build"];
    let reference = json("android/desktop-f2fs-v2.json");
    assert_eq!(build["branch"], branch);
    assert_eq!(build["commit"], entry["commit"]);
    assert_eq!(build["defconfig_sha256"], entry["config_sha256"]);
    assert_eq!(build["kernel_sha256"], trial["kernel_sha256"]);
    assert_eq!(trial["kernel_sha256"].as_str().unwrap().len(), 64);
    assert_eq!(trial["sdk_archive_sha256"], reference["sdk_archive_sha256"]);
    assert_eq!(trial["host_snapshot"], reference["host_snapshot"]);
    assert_eq!(trial["metadata_in_snapshot"], false);
    assert_eq!(trial["hardware_wrapped_key_tested"], false);
    assert_eq!(trial["physical_hardware_tested"], false);
    assert_eq!(trial["full_android_boot_required"], true);
    let boots = trial["runs"].as_array().unwrap();
    assert_eq!(boots.len(), 5);
    for (i, boot) in boots.iter().enumerate() {
        assert_eq!(
            boot["kernel"],
            format!(
                "{}-4k-canopy-lab-genksyms-android",
                entry["version"].as_str().unwrap()
            )
        );
        assert_eq!(boot["fs"], "f2fs");
        assert!(boot.get("native_btrfs").is_none());
        assert!(
            boot["mount_options"]
                .as_str()
                .unwrap()
                .split(',')
                .any(|s| s == "inlinecrypt")
        );
        for key in [
            "name",
            "before_sha256",
            "after_sha256",
            "framework",
            "user0_de_policy",
            "boot_completed_observed",
            "ce_available_observed",
            "clean_shutdown",
            "selinux_enforcing",
            "userdata_dm_mapping",
            "metadata_encryption",
            "fbe",
            "file_context_verified",
            "init_user0",
        ] {
            assert_eq!(boot[key], reference["runs"][i][key], "{branch} {key}");
        }
    }
    trial
}

#[test]
fn legacy_kernel_families_run_encrypted_f2fs_and_offline_clones() {
    let mut hashes = BTreeSet::new();
    for branch in [
        "android12-5.10",
        "android13-5.10",
        "android13-5.15",
        "android14-5.15",
        "android14-6.1",
    ] {
        let trial = check_legacy_f2fs(branch, "f2fs");
        assert!(hashes.insert(trial["kernel_sha256"].as_str().unwrap().to_owned()));
    }
}

#[test]
fn background_users_across_native_products() {
    let reference = json("android/users-btrfs.json");
    for ack in ["ack15", "ack16"] {
        let multi = json(&format!("android/{ack}-users.json"));
        assert_eq!(
            multi["kernel_sha256"],
            json(&format!("android/{ack}-app.json"))["kernel_sha256"]
        );
        assert_eq!(multi["runs"].as_array().unwrap().len(), 5);
        for (i, row) in multi["runs"].as_array().unwrap().iter().enumerate() {
            for field in [
                "background_user",
                "framework",
                "fs",
                "clean_shutdown",
                "fbe",
                "selinux_enforcing",
                "metadata_encryption",
            ] {
                assert_eq!(row[field], reference["runs"][i][field], "{ack} {field}");
            }
        }
    }
}

#[test]
fn a_full_f2fs_checkpoint_includes_the_unchanged_release_apk_and_its_volume() {
    let trial = check_legacy_f2fs("android12-5.10", "f2fs-app");
    let marker = check_legacy_f2fs("android12-5.10", "f2fs");
    assert_eq!(trial["build"], marker["build"]);
    let native = json("android/desktop-app-v3.json");
    let boots = trial["runs"].as_array().unwrap();
    for (i, row) in boots.iter().enumerate() {
        let app = &row["app"];
        for key in [
            "private_policy_before",
            "private_policy_after",
            "package",
            "apk_sha256",
            "started",
            "sample_bytes",
            "used_root_in_app",
        ] {
            assert_eq!(
                app[key], native["runs"][i]["native_btrfs"]["app"][key],
                "{key}"
            );
        }
        assert_eq!(app["private_after_sha256"].as_str().unwrap().len(), 64);
    }
    for (a, b) in [(0, 1), (1, 2), (0, 3), (2, 4)] {
        assert_eq!(
            boots[a]["app"]["private_after_sha256"],
            boots[b]["app"]["private_before_sha256"]
        );
    }
    for i in [0, 3] {
        assert_ne!(
            boots[i]["app"]["private_after_sha256"],
            boots[2]["app"]["private_after_sha256"]
        );
    }
}

fn check_sqlite_snapshot(name: &str, comparison: &str) -> Value {
    let result = json(&format!("android/{name}.json"));
    let app = json(&format!("android/{comparison}.json"));
    assert_eq!(result["host_snapshot"], false);
    assert_eq!(result["disk_files"], 1);
    assert_eq!(result["kernel_sha256"], app["kernel_sha256"]);
    let boots = result["runs"].as_array().unwrap();
    assert_eq!(boots.len(), 5);
    let a = &boots[0]["wal"];
    assert_eq!(a["journal_mode"], "wal");
    assert_eq!(a["synchronous"], "FULL");
    assert_eq!(a["writer_generation"], 99);
    assert_eq!(a["db_bytes"], 4096);
    assert!(a["committed_wal_bytes"].as_u64().unwrap() > 1 << 20);
    assert!(
        a["open_transaction_wal_bytes"].as_u64().unwrap()
            > a["committed_wal_bytes"].as_u64().unwrap() + 256 * 1024
    );
    assert_eq!(a["wal_sha256"].as_str().unwrap().len(), 64);
    for (i, (from, to)) in [(1, 1), (1, 2), (2, 2), (1, 3), (2, 2)]
        .into_iter()
        .enumerate()
    {
        let row = &boots[i];
        for key in [
            "framework",
            "kernel",
            "fs",
            "user0_de_policy",
            "selinux_enforcing",
            "metadata_encryption",
            "fbe",
            "clean_shutdown",
            "name",
        ] {
            assert_eq!(row[key], app["runs"][i][key], "{key}");
        }
        assert_eq!(row["wal"]["reader_generation"], from);
        assert_eq!(row["wal"]["generation_after"], to);
        assert_eq!(
            row["native_btrfs"]["selection"],
            app["runs"][i]["native_btrfs"]["selection"]
        );
        let log = if i == 3 {
            &row["wal"]["wal_sha256"]
        } else {
            &row["native_btrfs"]["snapshot_wal_sha256"]
        };
        assert_eq!(*log, a["wal_sha256"]);
    }
    result
}

#[test]
fn a_live_sqlite_snapshot_recovers_only_committed_rows() {
    check_sqlite_snapshot("sqlite-wal", "desktop-app-v3");
}

fn check_wal_restart(result: &Value, expect_replay: bool) {
    assert_eq!(result["tree_log_replay_observed"], expect_replay);
    assert_eq!(result["notreelog"], !expect_replay);
    assert_eq!(result["physical_power_loss_tested"], false);
    assert_eq!(result["hardware_wrapped_key_tested"], false);
    assert_eq!(result["metadata_in_snapshot"], false);
    assert_eq!(result["host_snapshot"], false);
    let interruption = &result["interrupted_boot"];
    assert_eq!(interruption["qemu_sigkill"], true);
    assert_eq!(interruption["guest_sync_after_commit_requested"], false);
    assert_eq!(interruption["clean_shutdown"], false);
    assert_eq!(interruption["wal"]["reader_generation"], 2);
    assert_eq!(interruption["wal"]["writer_generation"], 99);
    assert_eq!(interruption["wal"]["synchronous"], "FULL");
    assert!(
        interruption["wal"]["open_transaction_wal_bytes"]
            .as_u64()
            .unwrap()
            > interruption["wal"]["committed_wal_bytes"].as_u64().unwrap() + 256 * 1024
    );
    let runs = result["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 5);
    let digest = &runs[0]["wal"]["wal_sha256"];
    assert_eq!(digest.as_str().unwrap().len(), 64);
    for (i, pair) in [(1, 1), (2, 2), (2, 2), (1, 3), (2, 2)]
        .into_iter()
        .enumerate()
    {
        let boot = &runs[i];
        assert_eq!(boot["clean_shutdown"], true);
        assert_eq!(boot["wal"]["reader_generation"], pair.0);
        assert_eq!(boot["wal"]["generation_after"], pair.1);
        if i == 3 {
            assert_eq!(boot["wal"]["wal_sha256"], *digest);
        } else {
            assert_eq!(boot["native_btrfs"]["snapshot_wal_sha256"], *digest);
        }
    }
    for boot in runs.iter().chain([interruption]) {
        assert_eq!(
            boot["mount_options"]
                .as_str()
                .unwrap()
                .split(',')
                .any(|v| v == "notreelog"),
            !expect_replay
        );
        assert_eq!(boot["kernel"], runs[0]["kernel"]);
        assert_eq!(boot["fs"], "btrfs");
        assert_eq!(boot["framework"]["user0"], "RUNNING_UNLOCKED");
        for k in [
            "selinux_enforcing",
            "fbe",
            "metadata_encryption",
            "userdata_dm_mapping",
            "boot_completed_observed",
            "ce_available_observed",
        ] {
            assert_eq!(boot[k], true, "{k}");
        }
    }
    let recovery = &runs[1]["sqlite_recovery"];
    assert_eq!(recovery["integrity_check"], "ok");
    assert_eq!(recovery["committed_generation"], 2);
    assert_eq!(recovery["verified_rows"], 256);
    assert_eq!(recovery["saw_pending_generation"], false);
}

#[test]
fn distinguish_old_tree_log_failure_and_full_commit_control() {
    let before = json("android/sqlite-restart-failed.json");
    let full = json("android/sqlite-full-commit.json");
    assert_eq!(before["kernel_sha256"], full["kernel_sha256"]);
    assert_eq!(before["sdk_archive_sha256"], full["sdk_archive_sha256"]);
    assert_eq!(before["tree_log_replay_observed"], true);
    assert_eq!(before["sqlite_recovery_passed"], false);
    assert_eq!(before["sqlite_open_error"], 14);
    assert!(before["recovery_boot_context_errors"].as_u64().unwrap() > 0);
    assert_eq!(before["separate_copy"]["open_errno"], 2);
    check_wal_restart(&full, false);
}

#[test]
fn continuity_reopens_one_image_across_all_versioned_acks() {
    let controls = json("ack-audit.json");
    let branches = controls.as_array().unwrap();
    let mut hashes = BTreeSet::new();
    for (profile, n) in [("nine-ack", 9), ("5.4", 1), ("5.10", 1)] {
        let t = json(&format!("continuity/{profile}.json"));
        assert_eq!(t["kernel_count"], n);
        assert_eq!(t["fresh_image_bytes"], 512 << 20);
        for field in [
            "android_framework",
            "physical_device",
            "power_loss_simulated",
        ] {
            assert_eq!(t[field], false);
        }
        assert_eq!(t["synthetic"], true);
        assert_eq!(t["same_userdata_image"], true);
        let rows = t["runs"].as_array().unwrap();
        assert_eq!(rows.len(), 12);
        let sequence = [0, 1, 2, 3, 4, 5, 6, 7, 8, 8, 0, 8];
        let ids = [256, 256, 256, 258, 256, 258, 258, 256, 258, 258, 258, 258];
        for (i, row) in rows.iter().enumerate() {
            let branch = if n == 9 {
                sequence[i]
            } else {
                usize::from(profile == "5.10")
            };
            let reference = &branches[branch];
            assert!(
                row["kernel"]
                    .as_str()
                    .unwrap()
                    .starts_with(reference["version"].as_str().unwrap())
            );
            if n == 9 {
                assert_eq!(row["branch"], reference["branch"]);
                hashes.insert(row["image_sha256"].as_str().unwrap().to_owned());
            }
            assert_eq!(row["active_id"], ids[i]);
            assert_eq!(row["snapshot_id"], 257);
            assert_eq!(row["verified_snapshot_version"], 1);
            assert_eq!(row["snapshot_kept"], true);
            assert_eq!(row["snapshot_readonly"], true);
            assert_eq!(row["qemu_interrupted"], matches!(i, 2 | 3 | 6 | 9));
            assert_eq!(row["automatic_rollback"], matches!(i, 4 | 7));
            assert_eq!(row["offline_check"], true);
            assert_eq!(
                row["verified_version"].as_u64().unwrap_or_default(),
                [1, 2, 0, 0, 2, 0, 3, 2, 0, 3, 3, 3][i]
            );
            if i > 0 {
                assert_eq!(row["at_boot"], rows[i - 1]["phase"]);
            }
        }
        assert_eq!(rows[11]["phase"], "accepted");
    }
    assert_eq!(hashes.len(), 9);
}

#[test]
fn phone_v4_streams_round_trip_on_independent_filesystems() {
    let release = json("device/rmx3701-app-v4.json");
    assert_eq!(release["version"], "0.4.0");
    assert_eq!(release["installed_apk_sha256_verified"], true);
    assert_eq!(release["in_place_update_from"], "0.3.0");
    assert_eq!(release["system_data_fs"], "f2fs");
    assert_eq!(release["physical_userdata_migrated"], false);
    assert_eq!(release["screen_fix_v1_3_files_unchanged"], 13);
    let qa = &release["private_fixture"];
    for field in [
        "passed",
        "keep_rejected_drop",
        "compare_swapped",
        "same_native_executables",
        "independent_app_uid",
    ] {
        assert_eq!(qa[field], true);
    }
    assert_eq!(qa["batch"]["content_changes"], 0);
    assert_eq!(qa["batch"]["changed"], 2);
    assert_eq!(qa["batch"]["before_references"], 8_519_680);
    assert_eq!(qa["batch"]["after_references"], 393_216);
    assert_eq!(qa["pair_counts"]["added"], 1);
    assert_eq!(qa["pair_counts"]["same"], 2);
    assert_eq!(qa["scrub"]["clean"], true);
    let receive = json("device/send-v4.json");
    assert_eq!(
        receive["kernel_sha256"],
        json("continuity/nine-ack.json")["runs"][11]["image_sha256"]
    );
    let rows = receive["runs"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(row["version"], i + 1);
        for key in [
            "both_read_only",
            "base_still_unchanged",
            "contents_verified",
            "offline_check",
            "overwrite_refused",
            "original_names_restored",
        ] {
            assert_eq!(row[key], true);
        }
        assert_eq!(row["unpacked_bytes"], 8 << 20);
        assert_eq!(row["payload_bytes_per_file"], 4 << 20);
        for (part, field) in [
            ("full", "full_stream_bytes"),
            ("delta", "incremental_stream_bytes"),
        ] {
            let stream = &qa["streams"][format!("v{}-{part}", i + 1)];
            assert_eq!(row[field], stream["bytes"]);
            assert_eq!(stream["sha256"].as_str().unwrap().len(), 64);
        }
    }
    assert!(
        rows[1]["full_stream_bytes"].as_u64().unwrap()
            < rows[0]["full_stream_bytes"].as_u64().unwrap()
    );
}

#[test]
fn both_phone_stream_formats_are_received_on_the_same_nine_kernels() {
    let cases = json("continuity/receive.json");
    let disk = json("continuity/nine-ack.json");
    let reference = json("device/send-v4.json");
    let mut branches = BTreeSet::new();
    for item in cases["results"].as_array().unwrap() {
        assert!(branches.insert(item["branch"].as_str().unwrap()));
        let matched = disk["runs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["branch"] == item["branch"])
            .unwrap();
        assert_eq!(item["kernel_sha256"], matched["image_sha256"]);
        assert_eq!(item["kernel"], matched["kernel"]);
        assert_eq!(item["runs"], reference["runs"]);
        assert_eq!(item["receiver"], reference["receiver"]);
    }
    assert_eq!(branches.len(), 9);
}

#[test]
fn distinguish_memory_page_size_from_android_disk_geometry() {
    let d = json("geometry/desktop-16k.json");
    assert_eq!(d["page_size"], 16384);
    assert_eq!(d["node_size"], 16384);
    assert_eq!(d["sector_size"], 4096);
    assert_eq!(d["physical_device"], false);
    assert_eq!(d["other_geometry"]["sector_size"], 16384);
    assert_eq!(d["other_geometry"]["desktop_trial_passed"], false);
    let baseline = json("android/desktop-app-v3.json");
    let runs = d["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 5);
    for (i, row) in runs.iter().enumerate() {
        assert!(row["kernel"].as_str().unwrap().contains("-16k-"));
        assert_eq!(row["clean_shutdown"], true);
        assert_eq!(row["framework"]["user0"], "RUNNING_UNLOCKED");
        for key in [
            "apk_sha256",
            "private_policy_before",
            "private_policy_after",
        ] {
            assert_eq!(
                row["app"][key],
                baseline["runs"][i]["native_btrfs"]["app"][key]
            );
        }
    }
    for (a, b) in [(0, 1), (1, 2), (0, 3), (2, 4)] {
        assert_eq!(
            runs[a]["app"]["private_after_sha256"],
            runs[b]["app"]["private_before_sha256"]
        );
    }
}

#[test]
fn default_storage_mode_recovers_android_on_the_published_kernel_images() {
    let manager = json("device/rmx3701-app-v4.json")["workers_sha256"]["kernel"].clone();
    for (version, baseline) in [
        ("66", "ack15-app"),
        ("612", "ack16-app"),
        ("618", "desktop-app-v3"),
    ] {
        let result = json(&format!("recovery/ack-{version}.json"));
        let existing = json(&format!("android/{baseline}.json"));
        check_wal_restart(&result, false);
        assert_eq!(result["kernel_sha256"], existing["kernel_sha256"]);
        assert_eq!(result["sdk_archive_sha256"], existing["sdk_archive_sha256"]);
        for (i, row) in result["runs"].as_array().unwrap().iter().enumerate() {
            if i != 3 {
                assert_eq!(row["native_btrfs"]["manager_sha256"], manager);
            }
            assert_eq!(
                row["native_btrfs"]["selection"],
                existing["runs"][i]["native_btrfs"]["selection"]
            );
        }
    }
}

#[test]
fn storage_restart_discards_actual_pending_writes_before_mounting_again() {
    for (version, kind) in ["66", "612", "618"]
        .into_iter()
        .flat_map(|v| ["loss", "partial"].map(move |case| (v, case)))
    {
        let d = json(&format!("recovery/cache-{version}-{kind}.json"));
        let control = json(&format!("recovery/ack-{version}.json"));
        check_wal_restart(&d, false);
        assert_eq!(d["kernel_sha256"], control["kernel_sha256"]);
        let cache = &d["interrupted_boot"]["userdata_cache"];
        let number = |key: &str| cache[key].as_u64().unwrap();
        assert_eq!(cache["target"], "userdata");
        assert_eq!(cache["block_size"], 512);
        assert_eq!(cache["flush_acknowledged_at_cut"], false);
        assert!(number("flushes_completed") > 0 && number("write_requests") > 0);
        assert!(number("lost_sector_bytes") > 0);
        assert_eq!(
            number("pending_bytes"),
            number("destaged_sector_bytes")
                + number("lost_sector_bytes")
                + number("unchanged_sector_bytes")
        );
        assert_eq!(number("destaged_sector_bytes") > 0, kind == "partial");
        assert_eq!(
            cache["model"],
            if kind == "partial" {
                "persist_alternate_pages"
            } else {
                "lose_unflushed"
            }
        );
        assert_eq!(
            d["runs"][1]["sqlite_recovery"]["wal_bytes_before_open"],
            d["interrupted_boot"]["wal"]["committed_wal_bytes"]
        );
    }
}

fn assert_android_trial_restart(version: &str) {
    let row = json(&format!("recovery/trial-{version}.json"));
    let control = json(&format!("recovery/ack-{version}.json"));
    assert_eq!(row["kernel_sha256"], control["kernel_sha256"]);
    assert_eq!(row["disk_files"], 1);
    assert_eq!(row["host_snapshot"], false);
    assert_eq!(row["btrfs_default_modified"], false);
    assert_eq!(row["one_shot_launches"], 2);
    assert_eq!(row["return_to_original"], 2);
    let boots = row["runs"].as_array().unwrap();
    let release = json("device/rmx3701-app-v4.json");
    assert_eq!(boots.len(), 7);
    let opts = [256, 256, 256, 258, 256, 259, 256];
    for (index, item) in boots.iter().enumerate() {
        let stop = matches!(index, 3 | 5);
        let mount = item["mount_options"].as_str().unwrap();
        assert!(
            mount
                .split(',')
                .any(|v| v == format!("subvolid={}", opts[index]))
        );
        assert!(mount.split(',').any(|v| v == "notreelog"));
        assert_eq!(item["clean_shutdown"], !stop);
        if stop {
            assert_eq!(item["ticket_consumed_before_boot"], true);
            assert_eq!(item["qemu_sigkill"], true);
        }
        assert_eq!(item["boot_completed_observed"], index != 3);
        if index == 3 {
            continue;
        }
        let app = &item["native_btrfs"]["app"];
        assert_eq!(app["apk_sha256"], release["apk_sha256"]);
        assert_eq!(
            app["private_policy_after"],
            ["Zstd", "LZO", "LZO", "unused", "LZO", "Zlib", "LZO"][index]
        );
        assert_eq!(
            item["wal"]["generation_after"],
            [1, 2, 2, 0, 2, 3, 2][index]
        );
        if index >= 2 {
            assert_eq!(
                item["native_btrfs"]["selection"]["default_subvolume_modified"],
                false
            );
            assert_eq!(
                item["native_btrfs"]["selection"]["retained_failed_boot"],
                index >= 4
            );
        }
    }
    for (a, b) in [(0, 1), (1, 2), (2, 4), (0, 5), (4, 6)] {
        let left = &boots[a]["native_btrfs"]["app"]["private_after_sha256"];
        assert_eq!(left.as_str().unwrap().len(), 64);
        assert_eq!(
            *left,
            boots[b]["native_btrfs"]["app"]["private_before_sha256"]
        );
    }
}

#[test]
fn interrupted_android_trials_return_to_the_original() {
    for version in ["66", "612", "618"] {
        assert_android_trial_restart(version);
    }
}

#[test]
fn the_same_fault_images_are_accounted_for_in_offline_and_phone_trials() {
    let handset = json("device/rmx3701-recovery.json");
    assert_eq!(handset["physical_data_fs"], "f2fs");
    assert_eq!(handset["physical_userdata_migrated"], false);
    assert_eq!(handset["physical_power_cut"], false);
    assert_eq!(handset["temporary_fixture_removed"], true);
    assert_eq!(handset["screen_fix_files_unchanged"], 13);
    let mobile = handset["results"].as_array().unwrap();
    assert_eq!(mobile.len(), 8);
    for name in ["nine", "510"] {
        let series = json(&format!("recovery/offline-{name}.json"));
        assert_eq!(series["offline_controller"], true);
        assert_eq!(series["same_userdata_image"], true);
        let rows = series["runs"].as_array().unwrap();
        assert_eq!(rows.len(), 17);
        let mut previous = "empty";
        let mut faults = 0;
        for (i, r) in rows.iter().enumerate() {
            assert_eq!(r["at_boot"], previous);
            previous = r["phase"].as_str().unwrap();
            assert_eq!(r["offline_check"], true);
            if r["qemu_interrupted"] == true {
                let replay = &mobile[faults];
                faults += 1;
                assert_eq!(replay["interruption_step"], i);
                assert_eq!(replay["fault"], r["fault"]);
                if name == "nine" {
                    assert_eq!(r["branch"], replay["producer"]);
                }
                assert_eq!(replay["phase_before"], r["phase"]);
                for key in [
                    "transport_both_directions_verified",
                    "isolated_loop",
                    "mount_guard",
                    "offline_check",
                    "same_after_retry",
                    "read_only_checkpoint",
                ] {
                    assert_eq!(replay[key], true, "{key}");
                }
                assert_eq!(replay["active_version"], if i == 13 { 3 } else { 2 });
                assert_eq!(
                    replay["alternate_version"],
                    match i {
                        13 => 2,
                        11 => 3,
                        _ => 1,
                    }
                );
                assert_eq!(replay["snapshot_version"], 1);
            } else {
                assert_eq!(r["active_id"], if i == 14 { 263 } else { 256 });
                assert_eq!(r["verified_version"], if i == 14 { 3 } else { 2 });
                assert_eq!(r["verified_snapshot_version"], 1);
                assert_eq!(r["snapshot_kept"], true);
                if i > 0 {
                    assert_eq!(r["live_mount_refused"], true);
                }
            }
        }
        assert_eq!(faults, 8);
        assert_eq!(rows[16]["retained_roots"], 6);
        assert_eq!(previous, "returned");
    }
}

#[test]
fn every_successive_restart_checks_the_last_commit_not_just_a_constant_fixture() {
    let cycle = json("recovery/consecutive.json");
    let rounds = cycle["interruptions"].as_array().unwrap();
    let reference = cycle["runs"][0]["native_btrfs"]["app"]["private_after_sha256"]
        .as_str()
        .unwrap();
    let hashes = ["66", "612", "618"]
        .map(|v| json(&format!("recovery/ack-{v}.json"))["kernel_sha256"].clone());
    assert_eq!(rounds.len(), 12);
    assert_eq!(cycle["notreelog"], true);
    assert_eq!(cycle["host_snapshot"], false);
    assert_eq!(cycle["disk_files"], 1);
    assert_eq!(cycle["physical_power_loss_tested"], false);
    for (i, stop) in rounds.iter().enumerate() {
        assert_eq!(stop["kernel_sha256"], hashes[(i + 1) % 3]);
        assert_eq!(stop["private_image_sha256"], reference);
        assert_eq!(stop["qemu_sigkill"], true);
        assert_eq!(stop["framework"]["user0"], "RUNNING_UNLOCKED");
        assert_eq!(stop["wal"]["writer_generation"], 99);
        assert_eq!(stop["wal"]["reader_generation"], i + 2);
        let mode = &stop["userdata_cache"];
        assert_eq!(
            mode["model"],
            if i % 2 == 0 {
                "lose_unflushed"
            } else {
                "persist_alternate_pages"
            }
        );
        assert!(mode["lost_sector_bytes"].as_u64().unwrap() > 0);
        assert_eq!(mode["flush_acknowledged_at_cut"], false);
        if i > 0 {
            assert_eq!(stop["sqlite_recovery"]["committed_generation"], i + 1);
            assert_eq!(stop["sqlite_recovery"]["integrity_check"], "ok");
            assert_eq!(stop["sqlite_recovery"]["verified_rows"], 256);
        }
    }
    let boots = cycle["runs"].as_array().unwrap();
    assert_eq!(boots.len(), 5);
    assert_eq!(boots[1]["sqlite_recovery"]["committed_generation"], 13);
    assert_eq!(boots[1]["sqlite_recovery"]["verified_rows"], 256);
    for (i, (version, method)) in [
        (1, "Zstd"),
        (13, "LZO"),
        (13, "LZO"),
        (3, "Zlib"),
        (13, "LZO"),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(boots[i]["clean_shutdown"], true);
        assert_eq!(boots[i]["wal"]["generation_after"], version);
        assert_eq!(
            boots[i]["native_btrfs"]["app"]["private_policy_after"],
            method
        );
        assert_eq!(
            boots[i]["native_btrfs"]["app"]["apk_sha256"],
            json("device/rmx3701-app-v4.json")["apk_sha256"]
        );
    }
}

#[test]
fn an_unpublished_acceptance_cannot_select_a_trial_and_low_space_preserves_the_root() {
    let phone = json("device/rmx3701-recovery.json");
    assert_eq!(phone["second_run"]["matched_recovery_results"], true);
    assert_eq!(
        phone["second_run"]["verified_steps"],
        serde_json::json!([1, 3, 5, 6, 7, 9, 11, 13])
    );
    for set in ["nine", "510"] {
        let offline = json(&format!("recovery/offline-{set}.json"));
        let negative = json(&format!("recovery/negative-{set}.json"));
        assert_eq!(offline["controller_sha256"], negative["controller_sha256"]);
        assert_eq!(offline["controller_sha256"].as_str().unwrap().len(), 64);
        let runs = negative["runs"].as_array().unwrap();
        assert_eq!(runs.len(), 9);
        for (i, r) in runs.iter().enumerate() {
            assert_eq!(r["qemu_interrupted"], matches!(i, 0 | 2 | 3 | 5));
            assert_eq!(r["offline_check"], true);
            assert_eq!(r["external_controller"], true);
        }
        assert_eq!(runs[3]["fault"], "accept-before-publish");
        assert_eq!(runs[4]["active_id"], 256);
        assert_eq!(runs[4]["automatic_rollback"], true);
        let refused = &runs[6]["negative_cases"];
        for key in [
            "alias_refused",
            "nested_refused",
            "roots_unchanged",
            "low_space_refused",
        ] {
            assert_eq!(refused[key], true);
        }
        assert_eq!(refused["malformed_records_refused"], 5);
        assert!(refused["space_available_at_refusal"].as_u64().unwrap() <= 24 << 20);
        for key in ["read_only_status", "read_only_switch_refused"] {
            assert_eq!(runs[7]["negative_cases"][key], true);
        }
        assert_eq!(runs[8]["verified_version"], 2);
        assert_eq!(runs[8]["phase"], "returned");
    }
}

#[test]
fn recovery_from_the_secondary_superblock_is_verified_on_separate_files() {
    let test = json("recovery/mirror.json");
    for k in [
        "fixture_only",
        "source_unchanged",
        "damaged_input_unchanged",
        "secondary_check_passed",
        "repair_on_third_file_only",
        "both_copies_checked_after_repair",
    ] {
        assert_eq!(test[k], true);
    }
    assert_eq!(test["primary_available"], false);
    assert_eq!(test["blanked_offset"], 65536);
    assert_eq!(test["blanked_bytes"], 4096);
    for (i, (id, version)) in [(256, 2), (257, 1), (263, 3)].into_iter().enumerate() {
        let file = &test["extracted"][i];
        assert_eq!(file["id"], id);
        assert_eq!(file["version"], version);
        assert_eq!(file["checked_bytes"], 851968);
        assert_eq!(file["roles_verified"], 3);
    }
    assert_eq!(test["boot"]["phase"], "accepted");
    assert_eq!(test["boot"]["active_id"], 263);
    assert_eq!(test["boot"]["verified_version"], 3);
    assert_eq!(test["boot"]["verified_snapshot_version"], 1);
    assert_eq!(test["boot"]["offline_check"], true);
}
