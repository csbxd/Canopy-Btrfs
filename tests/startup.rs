// SPDX-License-Identifier: GPL-2.0-only
//! Keep the public experiment boundaries and cross-boot evidence checkable.
use serde_json::Value;
use std::collections::BTreeSet;

fn phone() -> Value {
    serde_json::from_str(include_str!("../evidence/device/rmx3701-startup.json")).unwrap()
}
fn kernels() -> Value {
    serde_json::from_str(include_str!("../evidence/recovery/startup-ack.json")).unwrap()
}
fn capture(row: &Value) {
    assert_eq!(row["signal"], 9);
    for k in ["interrupted", "sampled_before_unmount"] {
        assert_eq!(row[k], true);
    }
    assert_eq!(row["identical_reads"], 2);
}
#[test]
fn physical_start_order_and_scope() {
    let phone = phone();
    assert_eq!(phone["device"], "RMX3701");
    assert_eq!(phone["entry"], "rdinit=/canopy-preboot");
    assert_eq!(phone["volume_bytes"], 1_004_885_045_248u64);
    assert_eq!(phone["block_bytes"], 4096);
    for k in [
        "hardware",
        "temporary_boot",
        "android_init_preserved",
        "host_relay",
    ] {
        assert_eq!(phone[k], true);
    }
    for k in [
        "physical_userdata_replaced",
        "android_framework_on_btrfs",
        "formatted_phone",
        "hardware_power_cut",
        "security_configuration_changed",
    ] {
        assert_eq!(phone[k], false);
    }
    assert_eq!(phone["flashed_partitions"], 0);
    assert_eq!(phone["android_data_after"], "f2fs");
    let runs = phone["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 12);
    let mut exits = 0;
    for (i, boot) in runs.iter().enumerate() {
        assert_eq!(boot["boot"], i + 1);
        let order = [
            "rdinit",
            "btrfs",
            "first_stage_init",
            "second_stage_init",
            "vendor_late_fs",
            "f2fs",
            "post_fs_data",
        ]
        .map(|k| boot["kernel_log_us"][k].as_u64().unwrap());
        assert!(order.windows(2).all(|p| p[0] < p[1]));
        assert!((1..6000).contains(&boot["duration_ms"].as_u64().unwrap()));
        for k in [
            "boot_completed",
            "screen_service_applied",
            "boot_a_same_digest",
            "offline_data_checksums",
            "kernel_rehearsal",
            "report_readback",
            "fresh_boot",
        ] {
            assert_eq!(boot[k], true, "{k}");
        }
        assert_eq!(boot["screen_files_unchanged"], 13);
        for k in ["worker_sha256", "input_sha256", "output_sha256"] {
            let digest = boot[k].as_str().unwrap();
            assert_eq!(digest.len(), 64);
            assert!(digest.bytes().all(|b| b.is_ascii_hexdigit()));
        }
        let result = &boot["result"];
        assert_eq!(result["loop_released"], true);
        if result["interrupted"] == true {
            capture(result);
            exits += 1;
        } else {
            assert_eq!(result["mounted"], "/data");
            assert_eq!(result["subvolume"], "@userdata");
            assert_eq!(result["mount_guard"], true);
        }
        for state in ["before", "after", "recovered"]
            .iter()
            .map(|k| &result[*k])
            .filter(|v| !v.is_null())
        {
            assert_eq!(state["snapshot_id"], 257);
            assert_eq!(state["snapshot_verified"], true);
            let h = &state["health"];
            assert_eq!(h["devices"], 1);
            assert_eq!(h["sectorSize"], 4096);
            for e in ["read", "write", "flush", "generation", "corruption"] {
                assert_eq!(h["deviceErrors"][e], 0);
            }
        }
    }
    assert_eq!(exits, 5);
}
#[test]
fn original_trial_and_confirmation_edges() {
    let f = phone();
    let runs = &f["runs"].as_array().unwrap()[..11];
    let fs = &runs[0]["result"]["after"]["fsid"];
    for pair in runs.windows(2) {
        assert_eq!(pair[0]["output_sha256"], pair[1]["input_sha256"]);
        assert_eq!(pair[0]["output_bytes"], pair[1]["input_bytes"]);
        assert_eq!(pair[1]["result"]["before"]["fsid"], *fs);
    }
    let r = |n: usize| &runs[n - 1]["result"];
    for (i, point) in [
        (2, "trial-mounted"),
        (4, "after-exchange"),
        (5, "before-revert"),
        (7, "accept-before-publish"),
        (9, "accepted"),
    ] {
        assert_eq!(r(i)["event"], point);
    }
    assert_eq!(r(2)["data_mounted_at_cut"], true);
    for (i, phase, old) in [(3, "testing", 3), (6, "reverting", 1), (8, "testing", 3)] {
        assert_eq!(r(i)["before"]["phase"], phase);
        assert_eq!(r(i)["action"], "auto-return");
        assert_eq!(r(i)["before"]["active_version"], old);
        let after = &r(i)["recovered"];
        assert_eq!(after["active_id"], 256);
        assert_eq!(after["active_uuid"], r(1)["after"]["active_uuid"]);
        assert_eq!(after["alternate_id"], r(i)["before"]["active_id"]);
        assert_eq!(after["active_version"], 2);
        assert_eq!(after["alternate_version"], old);
    }
    assert_eq!(r(5)["before"]["phase"], "switching");
    assert_eq!(r(5)["before"]["active_id"], r(6)["before"]["active_id"]);
    assert_eq!(r(10)["action"], "accepted");
    assert_eq!(r(10)["verified_version"], 3);
    assert_eq!(r(10)["after"]["alternate_version"], 2);
    assert_eq!(r(11)["action"], "original");
    assert_eq!(r(11)["verified_version"], 2);
    assert_eq!(r(11)["after"]["alternate_version"], 3);
}

#[test]
fn acknowledged_records_survive_an_unrequested_interruption() {
    let f = phone();
    let flash = &f["ufs_input_before_boot_12"];
    for k in [
        "direct_io",
        "capture_readonly_check",
        "physical_capture_survived_reboot",
    ] {
        assert_eq!(flash[k], true);
    }
    assert_eq!(flash["system_data_replaced"], false);
    assert_eq!(flash["disk_bytes"], f["volume_bytes"]);
    assert_eq!(flash["sector_bytes"], f["block_bytes"]);
    capture(&flash["result"]);
    let interrupted = &flash["result"]["ordinary"];
    assert_eq!(interrupted["committed_rows"], 256);
    assert_eq!(interrupted["visible_rows"], 257);
    assert_eq!(interrupted["file_and_directory_fsync"], true);
    assert_eq!(interrupted["second_rename_synced"], false);
    let boot = &f["runs"][11];
    assert_eq!(boot["input_sha256"], flash["capture_sha256"]);
    let report = &boot["result"];
    for key in ["active_id", "active_uuid", "fsid"] {
        assert_eq!(report["before"][key], interrupted[key]);
    }
    for key in [
        "fresh_process_retry",
        "verified_mount",
        "all_rows_compared",
        "unsynced_replacement_lost",
    ] {
        assert_eq!(report[key], true);
    }
    assert_eq!(report["action"], "no-trial");
    assert_eq!(report["recovered_rows"], 256);
}
#[test]
fn ack_each_kernel_covers_both_suites() {
    let all = kernels();
    let groups = all["sequences"].as_array().unwrap();
    assert_eq!(groups.len(), 10);
    assert_eq!(all["hardware"], false);
    assert_eq!(all["android_framework"], false);
    let mut total = 0;
    let mut proofs = 0;
    let mut kernels = BTreeSet::new();
    for group in groups {
        let mut digests = BTreeSet::new();
        let name = group["name"].as_str().unwrap();
        assert!(kernels.insert(name));
        for (kind, len, verified) in [("normal", 17, 11), ("failures", 9, 6)] {
            let rows = group[kind].as_array().unwrap();
            assert_eq!(rows.len(), len);
            let mut successes = 0;
            let mut phase = "empty";
            for (index, run) in rows.iter().enumerate() {
                assert_eq!(run["at_boot"], phase);
                phase = run["phase"].as_str().unwrap();
                assert_eq!(run["step"], groups[0][kind][index]["step"]);
                assert_eq!(run["phase"], groups[0][kind][index]["phase"]);
                assert_eq!(run["offline_check"], true);
                assert_eq!(run["external_controller"], true);
                let proof = run["startup_verified"].as_bool().unwrap();
                assert_eq!(
                    run["startup_verified"],
                    groups[0][kind][index]["startup_verified"]
                );
                successes += usize::from(proof);
                digests.insert(run["image_sha256"].as_str().unwrap());
                total += 1;
            }
            assert_eq!(successes, verified);
            proofs += successes;
        }
        if name == "rotating" {
            assert_eq!(digests.len(), 9);
        } else {
            assert_eq!(digests.len(), 1);
            let row = groups[0]["normal"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["branch"] == name)
                .unwrap();
            assert!(digests.contains(row["image_sha256"].as_str().unwrap()));
        }
    }
    assert_eq!(total, 260);
    assert_eq!(proofs, 170);
    assert_eq!(all["boots"], total);
    assert_eq!(all["actions_verified"], proofs);
}
#[test]
fn release_binary_and_return_to_previous_ram_boot() {
    let f = phone();
    let negative = &f["unsupported_layout_check"];
    assert_eq!(
        negative["startup_sha256"],
        kernels()["binary_sha256"]["canopy-startup"]
    );
    for key in [
        "prepare_rejected",
        "verify_rejected",
        "receipt_directory_absent",
    ] {
        assert_eq!(negative[key], true);
    }
    let old = &f["return_to_previous_ram_boot"];
    for key in [
        "original_ramdisk",
        "boot_a_same_digest",
        "boot_completed",
        "no_test_rdinit",
        "screen_service_applied",
        "canopy_0_4_0_apk_unchanged",
        "no_test_mounts",
        "temporary_files_removed",
    ] {
        assert_eq!(old[key], true);
    }
    assert_eq!(old["storage"], "f2fs");
    assert_eq!(old["screen_files_unchanged"], 13);
    assert_eq!(old["launch_status"], "ok");
}

#[test]
fn offline_rebuilds_correspond_to_each_physical_input() {
    let a: Value =
        serde_json::from_str(include_str!("../evidence/device/rmx3701-assembly.json")).unwrap();
    let evidence = phone();
    let reports = a["runs"].as_array().unwrap();
    assert_eq!(reports.len(), evidence["runs"].as_array().unwrap().len());
    for row in reports {
        let n = row["boot"].as_u64().unwrap() as usize;
        for k in ["input_sha256", "worker_sha256", "round"] {
            assert_eq!(row[k], evidence["runs"][n - 1][k]);
        }
        assert_eq!(row["base_entries"], 15);
        assert_eq!(row["additional_entries"], 5);
        assert_eq!(row["cpio_byte_match"], true);
        assert_eq!(row["developer_image_byte_match"], true);
        assert_eq!(row["image_bytes"].as_u64().unwrap() % 4096, 0);
    }
    assert_eq!(a["phone_access"], false);
    assert_eq!(a["firmware_distributed"], false);
    assert_eq!(a["rejected"].as_array().unwrap().len(), 11);
}
