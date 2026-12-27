// SPDX-License-Identifier: GPL-2.0-only
//! Device-side read-only rehearsal. Never changes an existing DM table.
//! No writes to or mounting of any block device, no partition operations.
//! A fixed RMX3701 geometry is required. It prints only aggregate results.
use canopy::split::{BLOCK, GIB, Layout, PROFILE, SIZE, START, TAIL};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{self, Result},
    os::unix::fs::{FileExt, FileTypeExt},
    process::Command,
    thread,
    time::Duration,
};

const RAW: &str = "/dev/block/sda14";
const DM: &str = "/system/bin/dmctl";
const FRONT: &str = "canopy-preview-front";
const BACK: &str = "canopy-preview-back";
fn ensure(ok: bool, error: &'static str) -> Result<()> {
    if !ok {
        return Err(io::Error::other(error));
    }
    Ok(())
}
fn text(path: &str) -> Result<String> {
    Ok(fs::read_to_string(path)?.trim().to_string())
}
fn line(program: &str, args: &[&str]) -> Result<String> {
    let r = Command::new(program).args(args).output()?;
    ensure(r.status.success(), "system tool failed")?;
    Ok(String::from_utf8_lossy(&r.stdout).trim().to_string())
}
fn alone(folder: &str, device: &str) -> Result<()> {
    let items = fs::read_dir(folder)?
        .map(|e| e.map(|x| x.file_name()))
        .collect::<Result<Vec<_>>>()?;
    ensure(
        items.len() == 1 && items[0] == device,
        "unexpected topology",
    )
}
fn guard() -> Result<String> {
    ensure(
        std::env::args_os().len() == 1 && cfg!(target_os = "android"),
        "device rehearsal only",
    )?;
    for (k, v) in [
        ("ro.product.model", "RMX3701"),
        ("ro.build.display.id", PROFILE),
        ("sys.boot_completed", "1"),
        ("ro.crypto.state", "encrypted"),
        ("ro.crypto.type", "file"),
        ("ro.crypto.metadata.enabled", "true"),
        ("sys.user.0.ce_available", "true"),
    ] {
        ensure(
            line("/system/bin/getprop", &[k])? == v,
            "unmatched phone state",
        )?;
    }
    ensure(
        text("/sys/fs/selinux/enforce")? == "1"
            && text("/sys/class/block/sda14/dev")? == "8:14"
            && text("/sys/class/block/sda14/start")? == (START / 512).to_string()
            && text("/sys/class/block/sda14/size")? == (SIZE / 512).to_string()
            && text("/sys/class/block/sda/queue/logical_block_size")? == "4096"
            && fs::canonicalize("/dev/block/bootdevice/by-name/userdata")?.to_str() == Some(RAW)
            && fs::symlink_metadata(RAW)?.file_type().is_block_device(),
        "unmatched storage",
    )?;
    let path = fs::canonicalize("/dev/block/mapper/userdata")?;
    let node = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| io::Error::other("mapper"))?;
    ensure(
        node.starts_with("dm-") && node[3..].parse::<u32>().is_ok(),
        "mapper name",
    )?;
    let base = format!("/sys/class/block/{node}");
    ensure(
        text(&format!("{base}/size"))? == (SIZE / 512).to_string()
            && text(&format!("{base}/dm/name"))? == "userdata",
        "size mismatch",
    )?;
    alone(&format!("{base}/slaves"), "sda14")?;
    alone("/sys/class/block/sda14/holders", node)?;
    let mounts = text("/proc/1/mounts")?;
    let data: Vec<_> = mounts
        .lines()
        .map(|s| s.split_ascii_whitespace().collect::<Vec<_>>())
        .filter(|f| f.len() >= 4 && f[1] == "/data")
        .collect();
    ensure(
        data.len() == 1
            && data[0][0] == format!("/dev/block/{node}")
            && data[0][2] == "f2fs"
            && data[0][3].split(',').any(|f| f == "inlinecrypt"),
        "unexpected /data",
    )?;
    Ok(node.to_string())
}

#[derive(Debug, PartialEq, Eq, Copy, Clone)]
struct Extent {
    logical: u64,
    physical: u64,
    length: u64,
}
fn ranges(k: u64) -> Result<(Vec<Extent>, Vec<Extent>)> {
    let layout = Layout::new(k)
        .filter(|_| k > 0)
        .ok_or_else(|| io::Error::other("bad target"))?;
    let front = vec![Extent {
        logical: 0,
        physical: 0,
        length: layout.f2fs_bytes() / 512,
    }];
    let back = (0..k)
        .map(|i| Extent {
            logical: i * GIB / 512,
            physical: (layout.physical_chunk(i).unwrap().start - START) / 512,
            length: GIB / 512,
        })
        .collect();
    Ok((front, back))
}
fn table_check(name: &str, table: &str, ranges: &[Extent]) -> Result<()> {
    let mut lines = table.lines();
    ensure(
        lines.next() == Some(&format!("Targets in the device-mapper table for {name}:")),
        "DM header",
    )?;
    for e in ranges {
        ensure(
            lines.next()
                == Some(&format!(
                    "{}-{}: linear, 8:14 {}",
                    e.logical,
                    e.logical + e.length,
                    e.physical
                )),
            "DM range readback",
        )?;
    }
    ensure(lines.next().is_none(), "extra target")
}
struct Mapping {
    name: &'static str,
    created: bool,
}
impl Mapping {
    fn create(name: &'static str, ranges: &[Extent]) -> Result<Self> {
        ensure(
            [FRONT, BACK].contains(&name) && !ranges.is_empty(),
            "invalid map",
        )?;
        let mut cmd = Command::new(DM);
        cmd.args(["create", name, "-ro"]);
        for e in ranges {
            ensure(
                e.physical
                    .checked_add(e.length)
                    .is_some_and(|p| p <= (SIZE - TAIL) / 512)
                    && e.physical % 8 == 0
                    && e.length % 8 == 0,
                "unaligned extent",
            )?;
            cmd.arg("linear")
                .arg(e.logical.to_string())
                .arg(e.length.to_string())
                .arg(RAW)
                .arg(e.physical.to_string());
        }
        ensure(
            cmd.output()?.status.success(),
            "create read-only view failed",
        )?;
        Ok(Self {
            name,
            created: true,
        })
    }
    fn check(&self, raw: &File, ranges: &[Extent]) -> Result<usize> {
        let name = self.name;
        table_check(name, &line(DM, &["table", name])?, ranges)?;
        let node = line(DM, &["getpath", name])?;
        let num = node
            .strip_prefix("/dev/block/dm-")
            .and_then(|s| s.parse::<u32>().ok())
            .ok_or_else(|| io::Error::other("expected DM device"))?;
        let base = format!("/sys/class/block/dm-{num}");
        let total = ranges.iter().map(|e| e.length).sum::<u64>();
        ensure(
            text(&format!("{base}/dm/name"))? == name
                && text(&format!("{base}/size"))? == total.to_string()
                && text(&format!("{base}/ro"))? == "1",
            "not the expected read-only range",
        )?;
        alone(&format!("{base}/slaves"), "sda14")?;
        for _ in 0..50 {
            if fs::symlink_metadata(&node).is_ok() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        ensure(
            fs::symlink_metadata(&node)?.file_type().is_block_device(),
            "no block node",
        )?;
        let mapped = File::open(&node)?;
        let (mut a, mut b) = ([0u8; BLOCK as usize], [0u8; BLOCK as usize]);
        for e in ranges {
            for delta in [0, e.length * 512 - BLOCK] {
                raw.read_exact_at(&mut a, e.physical * 512 + delta)?;
                mapped.read_exact_at(&mut b, e.logical * 512 + delta)?;
                ensure(a == b, "boundary sample changed or mismatched")?;
            }
        }
        Ok(2 * ranges.len())
    }
    fn remove(&mut self) -> Result<()> {
        if self.created {
            line(DM, &["delete", self.name])?;
            self.created = false;
        }
        Ok(())
    }
}
impl Drop for Mapping {
    fn drop(&mut self) {
        let _ = self.remove();
    }
}
fn rehearsal(k: u64) -> Result<Value> {
    let before = guard()?;
    let raw = File::open(RAW)?;
    let (a, b) = ranges(k)?;
    let mut x = Mapping::create(FRONT, &a)?;
    let mut y = Mapping::create(BACK, &b)?;
    let checks = x.check(&raw, &a)? + y.check(&raw, &b)?;
    y.remove()?;
    x.remove()?;
    ensure(guard()? == before, "changed live device")?;
    Ok(
        json!({"btrfsGiB":k,"prefixBytes":a[0].length*512,"readOnlyTargets":a.len()+b.len(),
        "matchedBoundaryReads":checks,"removed":true,"systemDataUnchanged":true}),
    )
}
fn main() -> Result<()> {
    let results = [256, 257, 255, 256]
        .into_iter()
        .map(rehearsal)
        .collect::<Result<Vec<_>>>()?;
    println!(
        "{}",
        json!({"kind":"read-only-dm-rehearsal","profile":PROFILE,"physicalBytes":SIZE,
        "gptWrites":0,"formatted":false,"resized":false,"samples":results})
    );
    Ok(())
}

#[test]
fn ranges_are_in_bounds_and_ordered() {
    for n in [1, 128, 255, 256, 257, 883] {
        let (front, back) = ranges(n).unwrap();
        assert_eq!(front[0].length, back.last().unwrap().physical);
        assert_eq!(back[0].physical + back[0].length, (SIZE - TAIL) / 512);
        for pair in back.windows(2) {
            assert_eq!(pair[0].logical + pair[0].length, pair[1].logical);
            assert_eq!(pair[1].physical + pair[1].length, pair[0].physical);
        }
    }
    assert!(ranges(0).is_err());
    assert!(ranges(u64::MAX).is_err());
}
#[test]
fn exact_targets_only() {
    let mock = "Targets in the device-mapper table for canopy-preview-front:\n0-1425791136: linear, 8:14 0";
    let (r, _) = ranges(256).unwrap();
    table_check(FRONT, mock, &r).unwrap();
    assert!(table_check(FRONT, &mock.replace("8:14", "8:13"), &r).is_err());
    assert!(table_check(FRONT, &mock.replace("1136", "1137"), &r).is_err());
    assert!(table_check(FRONT, &format!("{mock}\nextra"), &r).is_err());
}
