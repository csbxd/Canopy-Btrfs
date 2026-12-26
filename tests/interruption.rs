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
    let big = lab.0.join("synthetic");
    File::create(&big).unwrap().set_len(84 << 20).unwrap();
    for id in ["big1", "big2", "file"] {
        let result = lab
            .exec(&["replace", id])
            .stdin(File::open(&big).unwrap())
            .output()
            .unwrap();
        if id == "file" {
            assert!(!result.status.success());
            assert!(String::from_utf8_lossy(&result.stderr).contains("os error 28"));
        } else {
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
        }
    }
    assert_eq!(lab.read("current"), b"retain this version");
    lab.run(&["remove", "big1"]);
    lab.run(&["snapshot", "after cleanup"]);
    lab.check();
}
