// SPDX-License-Identifier: GPL-2.0-only
#![cfg(all(
    feature = "fault-tests",
    target_os = "linux",
    not(feature = "embedded")
))]
use serde_json::Value;
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

struct Lab(PathBuf);
impl Lab {
    fn new() -> Self {
        let path =
            String::from_utf8(Command::new("mktemp").arg("-d").output().unwrap().stdout).unwrap();
        let folder = PathBuf::from(path.trim());
        assert!(folder.is_absolute() && folder.is_dir());
        let lab = Self(folder);
        assert!(
            Command::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("lab/mkimage.sh"))
                .arg(lab.image())
                .arg("256")
                .status()
                .unwrap()
                .success()
        );
        lab.run(&["init"]);
        lab
    }
    fn image(&self) -> PathBuf {
        self.0.join("volume")
    }
    fn exec(&self, args: &[&str]) -> Command {
        let mut process = Command::new(env!("CARGO_BIN_EXE_canopy"));
        process
            .arg("vault")
            .arg(self.image())
            .args(args)
            .env_remove("CANOPY_TEST_STOP");
        process
    }
    fn run(&self, args: &[&str]) -> Value {
        let output = self.exec(args).output().unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    }
    fn read(&self, id: &str) -> Vec<u8> {
        let output = self.exec(&["export", id, "file"]).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    }
    fn write(&self, data: &[u8], fault: Option<&str>) {
        let mut command = self.exec(&["replace", "file"]);
        if let Some(f) = fault {
            command.env("CANOPY_TEST_STOP", f);
        }
        let mut job = command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        job.stdin.take().unwrap().write_all(data).unwrap();
        assert_eq!(
            job.wait().unwrap().code(),
            Some(if fault.is_some() { 86 } else { 0 })
        );
    }
    fn check(&self) {
        let output = Command::new("btrfs")
            .args(["check", "--readonly"])
            .arg(self.image())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stderr),
            String::from_utf8_lossy(&output.stdout)
        );
    }
}
impl Drop for Lab {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn interrupt_restore() {
    for phase in ["backup", "candidate", "exchange", "commit"] {
        let lab = Lab::new();
        lab.write(b"first", None);
        let saved = lab.run(&["snapshot", "initial"]);
        let key = saved["snapshots"][0]["name"].as_str().unwrap();
        let uuid = saved["snapshots"][0]["uuid"].as_str().unwrap();
        lab.write(b"second", None);
        let status = lab
            .exec(&["restore", key, uuid])
            .env("CANOPY_TEST_STOP", phase)
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(86));
        let state = lab.run(&["status"]);
        let before = state["snapshots"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["label"] == "恢复前自动快照")
            .unwrap();
        let current = lab.read("current");
        assert_eq!(lab.read(before["name"].as_str().unwrap()), b"second");
        assert_eq!(lab.read(key), b"first");
        match phase {
            "backup" | "candidate" => assert_eq!(current, b"second"),
            "commit" => assert_eq!(current, b"first"),
            _ => assert!(current == b"first" || current == b"second"),
        }
        // A second transaction must succeed after recovering the pending clone.
        lab.run(&["restore", key, uuid]);
        assert_eq!(lab.read("current"), b"first");
        lab.check();
    }
}
#[test]
fn interrupt_replace() {
    for phase in ["file_synced", "file_renamed"] {
        let lab = Lab::new();
        let a = vec![0xaf; 400000];
        let b = vec![0xc2; 500000];
        lab.write(&a, None);
        lab.write(&b, Some(phase));
        let data = lab.read("current");
        assert!(data == a || data == b);
        if phase == "file_synced" {
            assert_eq!(data, a);
        }
        lab.write(b"ok", None);
        assert_eq!(lab.read("current"), b"ok");
        lab.check();
    }
}
#[test]
fn reject_parallel_and_low_space() {
    let lab = Lab::new();
    let locked = File::open(lab.image()).unwrap();
    locked.try_lock().unwrap();
    let output = lab.exec(&["status"]).output().unwrap();
    assert!(!output.status.success() && String::from_utf8_lossy(&output.stderr).contains("holds"));
    drop(locked);
    lab.write(b"retain this version", None);
    lab.run(&["policy", "none"]);
    // Chunk allocation varies between fresh Btrfs images. Drive pressure
    // from the observed budget, not a fixed number of successful imports.
    let chunk = lab.0.join("chunk");
    File::create(&chunk).unwrap().set_len(12 << 20).unwrap();
    let mut fillers = Vec::new();
    for i in 0..24 {
        if lab.run(&["status"])["available"].as_u64().unwrap() < 80 << 20 {
            break;
        }
        let id = format!("filler-{i}");
        let result = lab
            .exec(&["put", &id])
            .stdin(File::open(&chunk).unwrap())
            .output()
            .unwrap();
        if !result.status.success() {
            assert!(String::from_utf8_lossy(&result.stderr).contains("os error 28"));
            break;
        }
        fillers.push(id);
    }
    assert!(!fillers.is_empty());
    let big = lab.0.join("synthetic");
    File::create(&big).unwrap().set_len(96 << 20).unwrap();
    let result = lab
        .exec(&["replace", "file"])
        .stdin(File::open(&big).unwrap())
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("os error 28"));
    assert_eq!(lab.read("current"), b"retain this version");
    for id in fillers {
        lab.run(&["remove", &id]);
    }
    lab.run(&["snapshot", "after cleanup"]);
    lab.check();
}

#[test]
fn branching_history_survives_repeated_restores() {
    // Independent processes reopen the same image after every operation.
    // The model below lives outside Btrfs and is the expected file content.
    let lab = Lab::new();
    let mut history: Vec<(String, String, Vec<u8>)> = Vec::new();
    for round in 0usize..16 {
        let method = ["zstd", "lzo", "zlib", "none"][round % 4];
        lab.run(&["policy", method]);
        let mut data = format!("轮次 {round} · 测试数据 {method}\n")
            .repeat(4200)
            .into_bytes();
        data.extend((0..37 * round).map(|n| (n % 251) as u8));
        lab.write(&data, None);
        let title = format!("检查点 {round}");
        let state = lab.run(&["snapshot", &title]);
        let first = &state["snapshots"][0];
        assert_eq!(first["label"], title);
        assert_eq!(first["readOnly"], true);
        history.push((
            first["name"].as_str().unwrap().to_string(),
            first["uuid"].as_str().unwrap().to_string(),
            data.clone(),
        ));
        if round % 3 == 2 {
            let (name, uuid, want) = &history[round / 3];
            let out = lab.run(&["restore", name, uuid]);
            let auto = &out["snapshots"][0];
            assert_eq!(auto["label"], "恢复前自动快照");
            assert_eq!(lab.read(auto["name"].as_str().unwrap()), data);
            assert_eq!(&lab.read("current"), want);
        }
        if round % 4 == 3 {
            lab.check();
        }
    }
    // These snapshots include parents and descendants of writable clones.
    for (key, _, wanted) in &history {
        assert_eq!(&lab.read(key), wanted);
    }
    for (key, uuid, _) in history.iter().step_by(2) {
        lab.run(&["drop", key, uuid]);
    }
    for (key, _, wanted) in history.iter().skip(1).step_by(2) {
        assert_eq!(&lab.read(key), wanted);
    }
    let remaining = lab.run(&["status"]);
    assert_eq!(remaining["snapshots"].as_array().unwrap().len(), 13);
    lab.check();
}

#[test]
fn compare_two_historical_snapshots_and_keep_one_by_identity() {
    let lab = Lab::new();
    lab.write(b"left", None);
    let first = lab.run(&["snapshot", "duplicate"]);
    let left = &first["snapshots"][0];
    let a = left["name"].as_str().unwrap();
    let u = left["uuid"].as_str().unwrap();
    lab.write(b"next", None);
    lab.run(&["policy", "lzo"]);
    let next = lab.run(&["snapshot", "duplicate"]);
    let right = &next["snapshots"][0];
    let b = right["name"].as_str().unwrap();
    let v = right["uuid"].as_str().unwrap();
    lab.write(b"this is the active file", None);
    lab.run(&["policy", "none"]);
    let result = lab.run(&["compare-pair", a, u, b, v]);
    let diff = &result["comparison"];
    assert_eq!(result["policy"], "none");
    assert_eq!(diff["beforePolicy"], "zstd");
    assert_eq!(diff["currentPolicy"], "lzo");
    assert_eq!(diff["currentBytes"], 4);
    assert_eq!(diff["beforeBytes"], 4);
    assert_eq!(diff["counts"]["modified"], 1);
    assert_eq!(diff["targetUuid"], v);
    assert_eq!(diff["target"], b);
    for args in [
        &["compare-pair", a, v, b, u][..],
        &["compare-pair", a, u, b, u],
        &["compare-pair", a, u, a, u],
        &["keep", a, v, "on"],
        &["keep", a, u, "yes"],
    ] {
        assert!(!lab.exec(args).output().unwrap().status.success());
    }
    for _ in 0..2 {
        let state = lab.run(&["keep", a, u, "on"]);
        assert_eq!(state["snapshots"][1]["kept"], true);
        assert_eq!(state["snapshots"][0]["kept"], false);
        let output = lab.exec(&["drop", a, u]).output().unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("marked to keep"));
    }
    assert_eq!(lab.read("current"), b"this is the active file");
    lab.run(&["drop", b, v]);
    lab.run(&["restore", a, u]);
    assert_eq!(lab.read("current"), b"left");
    assert!(!lab.exec(&["drop", a, u]).output().unwrap().status.success());
    lab.run(&["keep", a, u, "off"]);
    lab.run(&["drop", a, u]);
    assert_eq!(
        lab.run(&["status"])["snapshots"].as_array().unwrap().len(),
        1
    );
    lab.check();
}

fn optimize_command(lab: &Lab, state: &Value) -> Command {
    lab.exec(&[
        "optimize",
        state["uuid"].as_str().unwrap(),
        &state["generation"].as_u64().unwrap().to_string(),
        state["policy"].as_str().unwrap(),
    ])
}

#[test]
fn interrupted_optimization_exposes_all_or_none_of_the_new_files() {
    for phase in [
        "optimize_backup",
        "optimize_partial",
        "optimize_staged",
        "optimize_exchange",
        "optimize_commit",
    ] {
        let lab = Lab::new();
        lab.run(&["policy", "none"]);
        let data = b"Opening a reflink should return exactly these bytes.\n".repeat(42000);
        lab.write(&data, None);
        lab.run(&["clone-file", "file", "copy"]);
        let start = lab.run(&["policy", "zstd"]);
        assert_eq!(start["optimizationPlan"]["eligible"], 2);
        let bytes = start["stored"].as_u64().unwrap();
        let cut = optimize_command(&lab, &start)
            .env("CANOPY_TEST_STOP", phase)
            .output()
            .unwrap();
        assert_eq!(
            cut.status.code(),
            Some(86),
            "{phase}: {}",
            String::from_utf8_lossy(&cut.stderr)
        );
        let after = lab.run(&["status"]);
        assert_eq!(after["snapshots"].as_array().unwrap().len(), 1);
        let old = &after["snapshots"][0];
        assert_eq!(old["label"], "批量压缩前");
        assert_eq!(lab.read(old["name"].as_str().unwrap()), data);
        assert_eq!(lab.read("current"), data);
        let copy = lab.exec(&["export", "current", "copy"]).output().unwrap();
        assert!(copy.status.success() && copy.stdout == data);
        let raw = after["stored"] == bytes;
        let files = after["files"].as_array().unwrap();
        assert_eq!(files.len(), 2);
        assert!(
            files
                .iter()
                .all(|f| f["methods"] == if raw { 1 } else { 8 })
        );
        match phase {
            "optimize_commit" => assert!(!raw),
            "optimize_exchange" => {}
            _ => assert!(raw),
        }
        if raw {
            assert!(
                optimize_command(&lab, &after)
                    .output()
                    .unwrap()
                    .status
                    .success()
            );
        }
        assert_eq!(lab.run(&["status"])["optimizationPlan"]["eligible"], 0);
        lab.check();
    }
}

#[test]
fn optimization_is_selective_checks_preview_and_retains_timestamps() {
    for (method, mask) in [("zstd", 8), ("lzo", 4), ("zlib", 2)] {
        let lab = Lab::new();
        lab.run(&["policy", "none"]);
        let data = b"Canopy repeated content\n".repeat(65536);
        lab.write(&data, None);
        // An inline file that is too small for the target codec to improve.
        let mut job = lab
            .exec(&["put", "tiny"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        job.stdin.take().unwrap().write_all(b"x").unwrap();
        assert!(job.wait().unwrap().success());
        let stale = lab.run(&["policy", method]);
        let before = lab.run(&["sample", "already-compressed"]);
        assert_eq!(before["optimizationPlan"]["eligible"], 2);
        assert_eq!(before["optimizationPlan"]["largest"], data.len());
        assert!(
            !optimize_command(&lab, &stale)
                .output()
                .unwrap()
                .status
                .success()
        );
        let run = optimize_command(&lab, &before).output().unwrap();
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        let after: Value = serde_json::from_slice(&run.stdout).unwrap();
        let summary = &after["optimization"];
        assert_eq!(summary["changed"], 1);
        assert_eq!(summary["changes"][0]["name"], "file");
        assert_eq!(summary["unchanged"], 2);
        assert_eq!(summary["attempted"], 2);
        assert_eq!(summary["beforeStored"], before["stored"]);
        assert_eq!(summary["afterStored"], after["stored"]);
        assert!(summary["reducedReferences"].as_u64().unwrap() > 0);
        assert_eq!(after["snapshots"].as_array().unwrap().len(), 1);
        assert_ne!(before["uuid"], after["uuid"]);
        for old in before["files"].as_array().unwrap() {
            let matching = after["files"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["name"] == old["name"])
                .unwrap();
            if old["name"] == "file" {
                assert_eq!(matching["methods"], mask);
                assert_eq!(matching["modified"], old["modified"]);
            } else {
                assert_eq!(matching, old);
            }
        }
        let second = optimize_command(&lab, &after).output().unwrap();
        assert!(
            second.status.success(),
            "{}",
            String::from_utf8_lossy(&second.stderr)
        );
        let no_gain: Value = serde_json::from_slice(&second.stdout).unwrap();
        assert_eq!(no_gain["uuid"], after["uuid"]);
        assert_eq!(no_gain["optimization"]["changed"], 0);
        assert_eq!(no_gain["optimization"]["backup"], Value::Null);
        assert_eq!(no_gain["snapshots"], after["snapshots"]);
        let snapshot = &after["snapshots"][0];
        let restored = lab.run(&[
            "restore",
            snapshot["name"].as_str().unwrap(),
            snapshot["uuid"].as_str().unwrap(),
        ]);
        assert_eq!(restored["stored"], before["stored"]);
        assert_eq!(lab.read("current"), data);
        lab.check();
    }
}

#[test]
fn streaming_a_snapshot_does_not_require_room_for_another_full_copy() {
    let lab = Lab::new();
    lab.run(&["sample", "file"]);
    let state = lab.run(&["snapshot", "base"]);
    let record = &state["snapshots"][0];
    let key = record["name"].as_str().unwrap();
    let uuid = record["uuid"].as_str().unwrap();
    lab.run(&["clone-file", "file", "copy"]);
    let added = lab.run(&["snapshot", "change"]);
    let second = &added["snapshots"][0];
    let name = second["name"].as_str().unwrap();
    let id = second["uuid"].as_str().unwrap();
    for (version, num) in [("v1", 1), ("v2", 2)] {
        let full = lab.exec(&["send", version, key, uuid]).output().unwrap();
        let delta = lab
            .exec(&["send", version, name, id, key, uuid])
            .output()
            .unwrap();
        for output in [&full, &delta] {
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(&output.stdout[..13], b"btrfs-stream\0");
            assert_eq!(&output.stdout[13..17], &[num, 0, 0, 0]);
        }
        assert!(delta.stdout.len() < full.stdout.len());
        assert_eq!(full.stdout.len() > 4 << 20, num == 1);
    }
    for invalid in [
        &["send", "v2", name, uuid][..],
        &["send", "v1", key, uuid, name, id],
        &["send", "v2", name, id, name, id],
        &["send", "v0", key, uuid],
        &["send", "v1", name, id, key, id],
    ] {
        let output = lab.exec(invalid).output().unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
    }
    // An interrupted consumer must not strand the image lock.
    let mut sender = lab
        .exec(&["send", "v1", key, uuid])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    drop(sender.stdout.take());
    let start = std::time::Instant::now();
    loop {
        if let Some(status) = sender.try_wait().unwrap() {
            assert!(!status.success());
            break;
        }
        if start.elapsed().as_secs() > 12 {
            let _ = sender.kill();
            let _ = sender.wait();
            panic!("blocked send worker");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let final_state = lab.run(&["status"]);
    assert_eq!(final_state["snapshots"], added["snapshots"]);
    lab.check();
}
