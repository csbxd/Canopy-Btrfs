// SPDX-License-Identifier: GPL-2.0-only
//! No ADB or reboot calls. Check the redacted phone evidence against the
//! protocol, including the two independent paths in the last restart.
use serde_json::Value;
use std::collections::BTreeSet;

fn evidence() -> Value {
    serde_json::from_str(include_str!("../evidence/device/rmx3701-autonomous.json")).unwrap()
}
#[test]
fn restart_scope_and_rollback_protection() {
    let e = evidence();
    assert_eq!(e["model"], "RMX3701");
    assert_eq!(e["hardware"], true);
    assert_eq!(e["actual_abrupt_restarts"], 4);
    assert_eq!(e["ordinary_control_restarts"], 3);
    assert_eq!(e["nominal_bytes_per_disk"], 1_004_885_045_248u64);
    for flag in [
        "hardware_power_removed",
        "android_shutdown_before_restart",
        "host_mediated_disk_transfer",
        "host_launched_recovery",
        "physical_userdata_replaced",
        "userdata_wiped",
        "crypto_policy_changed",
    ] {
        assert_eq!(e[flag], false, "{flag}");
    }
    for flag in [
        "operator_used_adb",
        "kernel_shutdown_callbacks_possible",
        "normal_reboot_no_duplicate",
        "qa_driver_removed",
        "inactive_module_did_not_provision",
        "same_template_different_files_and_root_uuids",
    ] {
        assert_eq!(e[flag], true, "{flag}");
    }
    assert_eq!(e["android_data_after"], "f2fs");
    let install = &e["installation"];
    assert_eq!(install["flashed"], serde_json::json!(["boot_a"]));
    assert_eq!(install["full_partition_readback_bytes"], 192 << 20);
    assert_eq!(install["screen_fix_files"], 13);
    assert!(install["unchanged_screen_checks"].as_u64().unwrap() >= 7);
    for flag in [
        "old_boot_verified_locally",
        "readback_matches_pretested_ram_image",
        "original_ramdisk_preserved",
        "kernel_config_matches",
        "slot_successful",
        "screen_service_success",
    ] {
        assert_eq!(install[flag], true, "{flag}");
    }
    assert_eq!(install["boot_image_published"], false);
    for key in ["power_apk", "kernel_module", "app_worker", "native_worker"] {
        let sha = e["build_sha256"][key].as_str().unwrap();
        assert!(sha.len() == 64 && sha.bytes().all(|v| v.is_ascii_hexdigit()));
    }
}
#[test]
fn five_local_decisions_across_four_hardware_restarts() {
    let e = evidence();
    let events = e["events"].as_array().unwrap();
    assert_eq!(e["automatic_handlers"], events.len());
    assert_eq!(events.len(), 5);
    let mut paths = BTreeSet::new();
    for (i, row) in events.iter().enumerate() {
        let restart = [1, 2, 3, 4, 4][i];
        assert_eq!(row["restart"], restart);
        assert!(paths.insert((restart, row["handler"].as_str().unwrap())));
        for k in [
            "same_fsid",
            "same_inode",
            "same_original_uuid",
            "automatic",
            "verified_snapshot",
        ] {
            assert_eq!(row[k], true);
        }
        assert_eq!(row["rows_written_and_synced"], 256);
        assert_eq!(row["visible_at_interruption"], 257);
        assert_eq!(row["read_back_rows"], 256);
        assert_eq!(row["bytes_compared"], 1 << 20);
        assert_eq!(row["active_after"], 256);
        assert_eq!(row["version"], 2);
        assert_eq!(row["health"]["sectorSize"], 4096);
        for k in ["write", "read", "flush", "corruption", "generation"] {
            assert_eq!(row["health"]["deviceErrors"][k], 0);
        }
        if row["mode"] == "trial" {
            assert_eq!(row["action"], "auto-return");
            assert_eq!(row["before"], "testing");
            assert_eq!(row["active_before"], row["alternate"]["id"]);
            assert_eq!(row["alternate"]["version"], 3);
            assert_eq!(row["alternate"]["rows"], 256);
        } else {
            assert_eq!(row["mode"], "ordinary");
            assert_eq!(row["active_before"], 256);
            assert_ne!(row["action"], "auto-return");
        }
        if (1..=3).contains(&i) {
            assert_eq!(row["handler"], "native Btrfs");
            assert_eq!(row["trigger"], "post-fs-data");
            assert_eq!(row["native_sequence"], i);
            for k in [
                "fresh_kernel_witness",
                "same_boot_retry",
                "verified_mount",
                "released",
            ] {
                assert_eq!(row[k], true);
            }
            let timing = &row["kernel_log_us"];
            let sequence = ["system_f2fs", "post_fs_data", "btrfs_scan", "zygote"]
                .map(|s| timing[s].as_u64().unwrap());
            assert!(sequence.windows(2).all(|p| p[0] < p[1]));
            assert!((1..6000).contains(&row["duration_ms"].as_u64().unwrap()));
        } else {
            assert_eq!(row["handler"], "app LKL");
            assert_eq!(
                row["trigger"],
                "android.intent.action.LOCKED_BOOT_COMPLETED"
            );
            assert_eq!(row["trigger_proven_by_system_log"], true);
            assert_eq!(row["boot_count_delta"], 1);
        }
    }
    assert_ne!(events[2]["alternate"]["id"], events[3]["alternate"]["id"]);
    assert!(
        events[3]["start_uptime_ms"].as_u64().unwrap()
            < events[4]["start_uptime_ms"].as_u64().unwrap()
    );
}
#[test]
fn both_volumes_are_checked_without_scrub_repair() {
    let e = evidence();
    for (i, label) in ["native", "app"].iter().enumerate() {
        let v = &e["followup_scrubs"][i];
        assert_eq!(v["scope"], *label);
        for k in ["loop_read_only", "mount_read_only", "same_original"] {
            assert_eq!(v[k], true);
        }
        assert_eq!(v["tree_log_replay"], false);
        assert_eq!(v["active"], 256);
        let audit = &v["scrub"];
        assert_eq!(audit["clean"], true);
        assert_eq!(audit["repairRequested"], false);
        for k in ["treeBytes", "dataBytes"] {
            assert!(audit[k].as_u64().unwrap() > 0);
        }
        for k in [
            "readErrors",
            "verifyErrors",
            "checksumErrors",
            "superErrors",
            "allocationErrors",
            "unverified",
            "noChecksum",
            "discardedChecksums",
            "uncorrectable",
            "corrected",
        ] {
            assert_eq!(audit[k], 0);
        }
    }
}
