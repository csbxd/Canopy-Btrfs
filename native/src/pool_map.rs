// SPDX-License-Identifier: GPL-2.0-only
//! Reverse *order* of 1 GiB linear extents. Every block inside a target
//! retains forward addressing. No other target types, aliases or paths.
use crate::{
    extent_record::{Boundary, Vote, locations, vote},
    split::{GIB, Layout, SIZE, START, TAIL},
};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Result},
    os::unix::{
        fs::{FileExt, FileTypeExt, MetadataExt},
        io::AsRawFd,
    },
    path::Path,
    thread,
    time::Duration,
};
const NAME: &str = "canopy-raw-v1";
const HDR: usize = 312;
const SPEC: usize = 40;
const CREATE: u32 = 0xc138fd03;
const REMOVE: u32 = 0xc138fd04;
const LOAD: u32 = 0xc138fd09;
const RESUME: u32 = 0xc138fd06;
const STATUS: u32 = 0xc138fd0c;
const TABLE: u32 = 16;
const LINEAR: u64 = GIB / 512;

fn test(ok: bool, why: &'static str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(io::Error::other(why))
    }
}
fn read(path: &str) -> Result<String> {
    Ok(fs::read_to_string(path)?.trim().to_string())
}
fn u32at(b: &[u8], pos: usize) -> u32 {
    u32::from_le_bytes(b[pos..pos + 4].try_into().unwrap())
}
fn u64at(b: &[u8], pos: usize) -> u64 {
    u64::from_le_bytes(b[pos..pos + 8].try_into().unwrap())
}
fn put(b: &mut [u8], pos: usize, n: u32) {
    b[pos..pos + 4].copy_from_slice(&n.to_le_bytes());
}
fn header(flags: u32, n: usize) -> Vec<u8> {
    let mut b = vec![0; HDR + n * 96];
    put(&mut b, 0, 4);
    put(&mut b, 12, (HDR + n * 96) as u32);
    put(&mut b, 16, HDR as u32);
    put(&mut b, 28, flags);
    b[48..48 + NAME.len()].copy_from_slice(NAME.as_bytes());
    b
}
fn table(k: usize, source: &str, ro: bool) -> Vec<u8> {
    let mut b = header(u32::from(ro), k);
    put(&mut b, 20, k as u32);
    for i in 0..k {
        let base = HDR + i * 96;
        b[base..base + 8].copy_from_slice(&(i as u64 * LINEAR).to_le_bytes());
        b[base + 8..base + 16].copy_from_slice(&LINEAR.to_le_bytes());
        put(&mut b, base + 20, 96);
        b[base + 24..base + 30].copy_from_slice(b"linear");
        let data = format!("{source} {}", (k - 1 - i) as u64 * LINEAR);
        b[base + SPEC..base + SPEC + data.len()].copy_from_slice(data.as_bytes());
    }
    b
}
fn verify(b: &[u8], k: usize, source: &str, ro: bool) -> Result<()> {
    test(
        b.len() >= HDR
            && u32at(b, 20) == k as u32
            && u32at(b, 28) & (1 | 32 | 256) == (32 | u32::from(ro)),
        "DM target count or access mismatch",
    )?;
    let start = u32at(b, 16) as usize;
    let mut base = start;
    for i in 0..k {
        test(
            base >= HDR && base + SPEC <= b.len(),
            "truncated linear map",
        )?;
        let params = format!("{source} {}\0", (k - 1 - i) as u64 * LINEAR);
        test(
            u64at(b, base) == i as u64 * LINEAR
                && u64at(b, base + 8) == LINEAR
                && b[base + 24..base + SPEC].starts_with(b"linear\0")
                && b[base + SPEC..].starts_with(params.as_bytes()),
            "unexpected linear extent",
        )?;
        base = start + u32at(b, base + 20) as usize;
    }
    Ok(())
}

fn call(dev: &File, req: u32, b: &mut [u8]) -> Result<()> {
    test(
        b.len() >= HDR && u32at(b, 12) as usize == b.len(),
        "DM header",
    )?;
    // SAFETY: linux/dm-ioctl.h v4, complete header and bounded target data.
    let r = unsafe { libc::ioctl(dev.as_raw_fd(), req as _, b.as_mut_ptr()) };
    if r < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
fn guest() -> bool {
    cfg!(target_os = "linux")
        && std::process::id() == 1
        && Path::new("/lab/canopy-synthetic-only").is_file()
        && fs::read_to_string("/proc/cmdline")
            .is_ok_and(|s| s.split_whitespace().any(|a| a == "canopy_lab=synthetic"))
}
pub fn pool_path() -> Result<&'static str> {
    if guest() {
        Ok("/dev/loop0p15")
    } else if cfg!(target_os = "android") {
        Ok("/dev/block/sda15")
    } else {
        Err(io::Error::other("not a supported environment"))
    }
}
pub fn inspect() -> Result<(Boundary, bool)> {
    let path = pool_path()?;
    let name = path.rsplit('/').next().unwrap();
    let front = if guest() { "loop0p14" } else { "sda14" };
    let sb = format!("/sys/class/block/{name}");
    let fa = format!("/sys/class/block/{front}");
    let len = read(&format!("{sb}/size"))?
        .parse::<u64>()
        .ok()
        .and_then(|n| n.checked_mul(512))
        .ok_or_else(|| io::Error::other("size"))?;
    let offsets = locations(len).ok_or_else(|| io::Error::other("pool size"))?;
    test(
        len < SIZE
            && fs::symlink_metadata(path)?.file_type().is_block_device()
            && read(&format!("{sb}/uevent"))?
                .lines()
                .any(|s| s == "PARTNAME=canopy_pool")
            && read(&format!("{fa}/uevent"))?
                .lines()
                .any(|s| s == "PARTNAME=userdata")
            && read(&format!("{sb}/start"))? == ((START + SIZE - len) / 512).to_string()
            && read(&format!("{fa}/start"))? == (START / 512).to_string()
            && read(&format!("{fa}/size"))? == ((SIZE - len) / 512).to_string(),
        "pool geometry mismatch",
    )?;
    let dev = File::open(path)?;
    let mut data = [[0; 64]; 3];
    for (buf, pos) in data.iter_mut().zip(offsets) {
        dev.read_exact_at(buf, pos)?;
    }
    let Vote::Selected(b, clean) = vote(&data) else {
        return Err(io::Error::other("no boundary quorum"));
    };
    test(
        u64::from(b.active) * GIB + TAIL == len
            && Layout::new(b.active.into()).unwrap().f2fs_bytes() == SIZE - len,
        "stale live capacity",
    )?;
    Ok((b, clean))
}
pub struct Mapping {
    dev: File,
    path: String,
    active: bool,
}
impl Mapping {
    /// Caller owns the new mapping exclusively. Never reload or remove a
    /// preexisting device. Always verify the kernel's active table.
    pub fn open(ro: bool) -> Result<Self> {
        let (b, clean) = inspect()?;
        test(clean, "incomplete record set")?;
        let parent = pool_path()?.rsplit('/').next().unwrap();
        let source = read(&format!("/sys/class/block/{parent}/dev"))?;
        test(
            source.len() < 22
                && source
                    .split_once(':')
                    .is_some_and(|(a, b)| a.parse::<u32>().is_ok() && b.parse::<u32>().is_ok()),
            "device number",
        )?;
        let k = b.active as usize;
        let control = if guest() {
            "/dev/mapper/control"
        } else {
            "/dev/device-mapper"
        };
        let dev = OpenOptions::new().read(true).write(true).open(control)?;
        let mut c = header(0, 0);
        call(&dev, CREATE, &mut c)?;
        let expected = u64at(&c, 40);
        let mut m = Self {
            dev,
            path: String::new(),
            active: true,
        };
        call(&m.dev, LOAD, &mut table(k, &source, ro))?;
        call(&m.dev, RESUME, &mut header(0, 0))?;
        let mut status = header(TABLE, k);
        call(&m.dev, STATUS, &mut status)?;
        test(u64at(&status, 40) == expected, "DM device changed")?;
        verify(&status, k, &source, ro)?;
        let minor = libc::minor(expected as _);
        let name = format!("dm-{minor}");
        m.path = if guest() {
            format!("/dev/{name}")
        } else {
            format!("/dev/block/{name}")
        };
        for _ in 0..100 {
            if Path::new(&m.path).exists() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let meta = fs::symlink_metadata(&m.path)?;
        let root = format!("/sys/class/block/{name}");
        test(
            meta.file_type().is_block_device()
                && meta.rdev() == expected
                && read(&format!("{root}/dm/name"))? == NAME
                && read(&format!("{root}/size"))? == (u64::from(b.active) * LINEAR).to_string()
                && read(&format!("{root}/ro"))? == if ro { "1" } else { "0" },
            "DM device readback",
        )?;
        Ok(m)
    }
    pub fn path(&self) -> &str {
        &self.path
    }
    pub fn close(&mut self) -> Result<()> {
        if self.active {
            call(&self.dev, REMOVE, &mut header(0, 0))?;
            self.active = false;
        }
        Ok(())
    }
}
impl Drop for Mapping {
    fn drop(&mut self) {
        let _ = self.close();
    }
}
#[test]
fn reject_wrong_dm_offset_and_read_only_status() {
    let mut t = table(3, "8:15", true);
    put(&mut t, 28, 33);
    for i in 0..3 {
        put(&mut t, HDR + 96 * i + 20, 96 * (i as u32 + 1));
    }
    verify(&t, 3, "8:15", true).unwrap();
    assert!(verify(&t, 3, "8:15", false).is_err());
    assert!(verify(&t, 3, "8:14", true).is_err());
    t[HDR + 96 + SPEC + 5] ^= 1;
    assert!(verify(&t, 3, "8:15", true).is_err());
}
