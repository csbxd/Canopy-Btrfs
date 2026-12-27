// SPDX-License-Identifier: GPL-2.0-only
//! Build an offline reader for the sanitized, measured RMX3701 transitions.
use canopy::split::{BLOCK, GIB, Layout, SIZE, START, TAIL};
use serde_json::{Value, json};

fn sample() -> Value {
    serde_json::from_str(include_str!("../evidence/device/rmx3701-dual.json")).unwrap()
}
fn verified(d: &Value) -> bool {
    let p = &d["physical"];
    let a = &d["app"];
    let data = &d["data"];
    if d["model"] != "RMX3701"
        || d["gptWritten"] != false
        || d["bootImageReadbackMatched"] != true
        || p["userdataStart512"] != START / 512
        || p["userdataSectors512"] != SIZE / 512
        || p["gapBytes"] != TAIL
        || p["fileBacked"] != false
        || p["inheritsFbe"] != false
        || p["finalF2fsSectors512"] != Layout::new(256).unwrap().f2fs_bytes() / 512
        || p["finalPoolStart512"] != (START + SIZE - 256 * GIB - TAIL) / 512
        || p["finalPoolSectors512"] != (256 * GIB + TAIL) / 512
        || data["fs"] != "f2fs"
        || data["type"] != "file"
        || data["ceAvailable"] != true
        || data["metadataEncryptionReported"] != true
        || data["inlinecryptMounted"] != true
        || a["sliderTargetsGiB"] != json!([255, 256])
        || a["rebootsPerChange"] != json!([1, 1])
        || a["releaseVersion"] != env!("CARGO_PKG_VERSION")
        || d["scrubAfterInterruption"]["clean"] != true
        || d["scrubAfterInterruption"]["repairRequested"] != false
        || d["fixture"]["compression"] != "zstd"
        || d["fixture"]["bytes"] != 4194304
        || d["fixture"]["storedBytes"] != 131072
    {
        return false;
    }
    let Some(rows) = d["boots"].as_array() else {
        return false;
    };
    let expected = [
        ("initial", 1, 0, 256, "initialized"),
        ("app-return", 2, 256, 255, "f2fs-grown"),
        ("app-expand", 3, 255, 256, "btrfs-grown"),
        ("abrupt", 3, 255, 256, "reopened"),
        ("prepared-only", 3, 255, 256, "cancelled-untouched"),
    ];
    if rows.len() != expected.len() {
        return false;
    }
    for (row, (kind, seq, previous, k, op)) in rows.iter().zip(expected) {
        let layout = Layout::new(k).unwrap();
        if row["case"] != kind
            || row["sequence"] != seq
            || row["previousGiB"] != previous
            || row["btrfsGiB"] != k
            || row["action"] != op
            || row["f2fsDeviceBytes"] != layout.f2fs_bytes()
            || row["f2fsBlockCount"] != layout.projected_f2fs() / BLOCK
            || row["screenFilesEqual"] != 13
            || row["screenServiceOK"] != true
            || row["gptEqual"] != true
            || row["f2fsApplicationHashEqual"] != true
            || row["checkpointPairs"] != 2
            || row["btrfsRecords"] != 256
            || row["currentAndSnapshotSha256Match"] != true
            || row["snapshotIdentityPreserved"] != true
            || !row["btrfsErrors"]
                .as_object()
                .is_some_and(|v| v.len() == 5 && v.values().all(|x| x == 0))
        {
            return false;
        }
        let mut previous_stamp = 0.0;
        for event in [
            "beforePublish",
            "firstStageDone",
            "insideMount",
            "f2fsMounted",
            "btrfsOpened",
        ] {
            let Some(t) = row["kernelSeconds"][event].as_f64() else {
                return false;
            };
            if t <= previous_stamp {
                return false;
            }
            previous_stamp = t;
        }
    }
    let r = &d["interruption"];
    matches!((r["firstOpenSeconds"].as_f64(),r["replaySeconds"].as_f64(),r["secondOpenSeconds"].as_f64()),(Some(a),Some(b),Some(c))if a<b&&b<c)
        && r["mounted"] == true
        && r["earlierLogEmpty"] == true
        && r["primaryLogNonzero"] == true
        && r["backupUnchanged"] == true
        && r["mirrorsRead"] == 2
        && r["physicalPowerCut"] == false
        && r["hostTransferredVolumeDuringRecovery"] == false
        && r["controllerVerifiedBeforeAdb"] == true
        && r["oldGeneration"] == 48
        && r["fsyncGeneration"] == 48
        && r["reopenedGeneration"] == 50
}

fn main() {
    let d = sample();
    assert!(verified(&d), "inconsistent evidence");
    let page = include_str!("../docs/dual.html.in");
    assert_eq!(page.matches("/*MEASUREMENTS*/").count(), 1);
    println!(
        "{}",
        page.replace("/*MEASUREMENTS*/", &d.to_string().replace('<', "\\u003c"))
    );
}
#[test]
fn reject_false_claims() {
    assert!(verified(&sample()));
    for (path, value) in [
        ("/gptWritten", json!(true)),
        ("/physical/fileBacked", json!(true)),
        ("/interruption/physicalPowerCut", json!(true)),
        ("/interruption/replaySeconds", json!(100)),
        ("/boots/1/sequence", json!(3)),
        ("/boots/0/f2fsBlockCount", json!(0)),
        ("/boots/2/screenFilesEqual", json!(12)),
        ("/boots/3/btrfsErrors/flush", json!(1)),
        ("/boots/4/snapshotIdentityPreserved", json!(false)),
        ("/app/rebootsPerChange/1", json!(2)),
        ("/data/inlinecryptMounted", json!(false)),
        ("/scrubAfterInterruption/clean", json!(false)),
    ] {
        let mut d = sample();
        *d.pointer_mut(path).unwrap() = value;
        assert!(!verified(&d), "{path}");
    }
}
