// SPDX-License-Identifier: GPL-2.0-only
//! QEMU PID 1 only. This is a functional compatibility test of the existing
//! Linux fscrypt v2 API. No keys, block devices or partitions from a phone.
use crate::{
    lab::{capabilities, loop_device, mount, umount},
    sys::*,
};
use serde_json::{Value, json};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Result, Seek, SeekFrom, Write},
    path::Path,
};

const MNT: &str = "/data";
const OUTER: &str = "/lab/carrier";
fn inner_size() -> u64 {
    if unsafe { libc::sysconf(libc::_SC_PAGESIZE) } == 16384 {
        512 << 20
    } else {
        144 << 20
    }
}
pub struct SyntheticKey([u8; 64]);
impl SyntheticKey {
    pub fn fresh() -> Result<Self> {
        let mut raw = [0; 64];
        File::open("/dev/urandom")?.read_exact(&mut raw)?;
        Ok(Self(raw))
    }
    pub fn add(&self, root: &Fd) -> Result<[u8; 16]> {
        // fscrypt_add_key_arg is 80 bytes followed by raw_size bytes.
        let mut a = [0u8; 144];
        put32(&mut a, 0, 2); // FSCRYPT_KEY_SPEC_TYPE_IDENTIFIER
        put32(&mut a, 40, 64);
        a[80..].copy_from_slice(&self.0);
        let result = unsafe { root.ioctl(0xc0506617, &mut a) };
        a[80..].fill(0);
        result.ctx("FS_IOC_ADD_ENCRYPTION_KEY")?;
        Ok(a[8..24].try_into().unwrap())
    }
}
impl Drop for SyntheticKey {
    fn drop(&mut self) {
        for value in &mut self.0 {
            unsafe { std::ptr::write_volatile(value, 0) }
        }
    }
}
pub fn set_policy(dir: &Fd, id: [u8; 16], flags: u8) -> Result<()> {
    // Standard kernel fscrypt v2: AES-256-XTS contents, AES-256-CTS names.
    let mut policy = [0u8; 24];
    policy[..4].copy_from_slice(&[2, 1, 4, flags]);
    policy[8..].copy_from_slice(&id);
    unsafe { dir.ioctl(0x800c6613, &mut policy) }?;
    let mut check = [0u8; 32];
    put64(&mut check, 0, 24);
    unsafe { dir.ioctl(0xc0096616, &mut check) }?;
    if u64at(&check, 0) != 24 || check[8..] != policy {
        return Err(bad("v2 policy mismatch"));
    }
    Ok(())
}
fn create_inner() -> Result<()> {
    let mut input = File::open("/lab/f2fs.raw")?;
    if input.metadata()?.len() != inner_size() {
        return err(libc::EINVAL);
    }
    let mut f = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(format!("{OUTER}/carrier/data.img"))?;
    f.set_len(inner_size())?;
    let mut buf = [0; 65536];
    for block in 0..inner_size() / 65536 {
        input.read_exact(&mut buf)?;
        if buf.iter().any(|b| *b != 0) {
            f.seek(SeekFrom::Start(block * 65536))?;
            f.write_all(&buf)?;
        }
    }
    f.sync_all()
}
fn with_inner<T>(folder: &str, action: impl FnOnce(Fd) -> Result<T>) -> Result<T> {
    let img = OpenOptions::new()
        .read(true)
        .write(true)
        .open(format!("{OUTER}/{folder}/data.img"))?;
    let (device, node) = loop_device(&img).ctx("inner loop")?;
    mount(&node, MNT, "f2fs", "inlinecrypt,background_gc=off").ctx("F2FS mount")?;
    let root = Fd::root(MNT)?;
    let value = action(root)?;
    umount(MNT).ctx("F2FS unmount")?;
    drop(device);
    img.sync_all()?;
    Ok(value)
}
fn check(mut fd: Fd, data: &[u8]) -> Result<()> {
    let mut got = Vec::new();
    fd.read_to_end(&mut got)?;
    if got != data {
        return Err(bad("inner view mismatch"));
    }
    Ok(())
}

pub fn experiment() -> Result<Value> {
    if std::process::id() != 1 || !Path::new("/canopy-guest").is_file() {
        return err(libc::EPERM);
    }
    fs::create_dir(OUTER)?;
    fs::create_dir(MNT)?;
    let mut outer = crate::metadata::Disk::new()?;
    let node = outer.path();
    mount(&node, OUTER, "btrfs", "subvolid=5").ctx("outer mount")?;
    let root = Fd::root(OUTER)?;
    root.make_subvolume("carrier", None, false)?;
    let carrier = root.dir("carrier")?;
    carrier.property(Some("zstd"))?;
    create_inner().ctx("sparse synthetic F2FS")?;
    let de = SyntheticKey::fresh()?;
    let ce = SyntheticKey::fresh()?;
    let bytes = b"Android data on Btrfs. Example. ".repeat(131072);
    println!("CANOPY_LAYER outer mounted, opening F2FS");
    let controls = with_inner("carrier", |inner| {
        let c = capabilities(&inner).ctx("F2FS control capabilities")?;
        for (folder, key) in [("device", &de), ("credential", &ce)] {
            inner.mkdir(folder)?;
            let id = key.add(&inner)?;
            let child = inner.dir(folder)?;
            // PAD_16 + IV_INO_LBLK_64, mirroring inlinecrypt_optimized.
            // Uses a synthetic raw key, not the phone's wrappedkey_v0.
            set_policy(&child, id, 0x0a).ctx("F2FS policy v2")?;
            let mut file = child.create("record")?;
            file.write_all(&bytes)?;
            file.sync_file()?;
        }
        inner.sync_fs()?;
        Ok(c)
    })
    .ctx("F2FS initial provision")?;
    carrier.sync_fs()?;
    let usage = carrier.reader("data.img")?.measure()?;
    let snap = root.make_subvolume("offline", Some(&carrier), true)?;
    println!("CANOPY_LAYER offline read-only snapshot created");
    drop(carrier);
    drop(root);
    umount(OUTER)?;
    outer.cycle()?;
    mount(&node, OUTER, "btrfs", "subvolid=5")?;
    let root = Fd::root(OUTER)?;
    let carrier = root.dir("carrier")?;
    with_inner("carrier", |inner| {
        de.add(&inner)?;
        ce.add(&inner)?;
        let user = inner.dir("credential")?;
        check(user.reader("record")?, &bytes)?;
        user.unlink("record")?;
        user.create("record")?.write_all(b"version two")?;
        inner.sync_fs()
    })
    .ctx("second version")?;
    let frozen = root.dir("offline")?;
    root.make_subvolume("restored", Some(&frozen), false)?;
    with_inner("restored", |inner| {
        // The kernel starts with a fresh key set after a full unmount. Only
        // the test process holds these two throwaway keys.
        de.add(&inner)?;
        check(inner.dir("device")?.reader("record")?, &bytes)?;
        ce.add(&inner)?;
        check(inner.dir("credential")?.reader("record")?, &bytes)
    })
    .ctx("reopen snapshot clone")?;
    with_inner("carrier", |inner| {
        ce.add(&inner)?;
        check(inner.dir("credential")?.reader("record")?, b"version two")
    })
    .ctx("verify active F2FS")?;
    drop(frozen);
    drop(carrier);
    drop(root);
    umount(OUTER)?;
    let dm = outer.finish()?;
    Ok(
        json!({"carrier":"Btrfs","inner":"F2FS","mount":MNT,"offline_snapshot":snap.read_only,
        "new_and_old_versions_verified":true,"synthetic_fscrypt_v2_domains":2,
        "policy":"AES-256-XTS/AES-256-CTS, PAD_16 + IV_INO_LBLK_64",
        "hardware_wrapped_key_tested":false,"keymint_tested":false,
        "dm_default_key_tested":dm,"inner_controls":controls,
        "image_bytes":inner_size(),"page_size":unsafe{libc::sysconf(libc::_SC_PAGESIZE)},"file_extent_references":usage.extents,
        "referenced_extent_bytes":usage.stored,"encoded_logical_bytes":usage.encoded}),
    )
}

fn key_status(dir: &Fd, id: &[u8; 16], expected: u32) -> Result<()> {
    // FS_IOC_GET_ENCRYPTION_KEY_STATUS only returns state, never key data.
    let mut arg = [0u8; 128];
    put32(&mut arg, 0, 2);
    arg[8..24].copy_from_slice(id);
    unsafe { dir.ioctl(0xc080661a, &mut arg) }?;
    if u32at(&arg, 64) != expected {
        return Err(bad("unexpected synthetic key status"));
    }
    Ok(())
}
/// Guest-only, with separate directories for standard v2 and the Android
/// policy probe. Never infer device compatibility from the standard profile.
pub fn native_experiment() -> Result<Value> {
    if std::process::id() != 1 || !Path::new("/canopy-guest").is_file() {
        return err(libc::EPERM);
    }
    use crate::btrfs::DATA;
    use crate::volume::*;
    let base = "/mnt/canopy";
    fs::create_dir_all(base)?;
    fs::create_dir(MNT)?;
    let mut img = crate::metadata::Disk::new()?;
    let node = img.path();
    mount(&node, base, "btrfs", "subvolid=5")?;
    let top = Fd::root(base)?;
    layout(&top)?;
    mount(&node, MNT, "btrfs", "subvol=@userdata")?;
    let v = Volume::open(top, Some(Fd::root(MNT)?), true)?;
    println!("CANOPY_NATIVE mounted");
    let first = SyntheticKey::fresh()?;
    let second = SyntheticKey::fresh()?;
    let id = first.add(&v.data)?;
    let other = second.add(&v.data)?;
    if other == id {
        return Err(bad("independent test keys expected"));
    }
    key_status(&v.data, &id, 2)?;
    key_status(&v.data, &other, 2)?;
    v.data.mkdir("policy-probe")?;
    let profile = set_policy(&v.data.dir("policy-probe")?, id, 0x0a);
    let profile_errno = profile
        .as_ref()
        .err()
        .and_then(std::io::Error::raw_os_error);
    println!("CANOPY_NATIVE PAD_16 + IV_INO_LBLK_64 errno={profile_errno:?}");
    let sample = b"Android data on Btrfs. Example. ".repeat(131072);
    for (domain, identifier) in [("device", id), ("credential", other)] {
        v.data.mkdir(domain)?;
        let dir = v.data.dir(domain)?;
        set_policy(&dir, identifier, 2).ctx("set standard v2 policy")?;
        println!("CANOPY_NATIVE {domain} policy verified");
        dir.property(Some("zstd"))?;
        let mut f = dir.create("安卓测试.txt")?;
        f.write_all(&sample)?;
        f.sync_file()?;
        drop(f);
        dir.sync_fs()?;
        check(dir.reader("安卓测试.txt")?, &sample)?;
        println!("CANOPY_NATIVE {domain} file verified");
    }
    let usage = v.data.dir("device")?.reader("安卓测试.txt")?.measure()?;
    if usage.extents == 0
        || usage.encrypted_extents != usage.extents
        || usage.encoded != sample.len() as u64
        || usage.methods != 8
    {
        return Err(bad("expected encrypted Zstd file extents"));
    }
    let (name, snap) = v.save("offline-check")?;
    let live = v.data.dir("credential")?;
    live.unlink("安卓测试.txt")?;
    live.create("安卓测试.txt")?.write_all(b"generation two")?;
    live.sync_fs()?;
    let (frozen, _) = v.snapshot(&name)?;
    check(frozen.dir("credential")?.reader("安卓测试.txt")?, &sample)?;
    v.top.make_subvolume("clone", Some(&frozen), false)?;
    drop(live);
    drop(frozen);
    drop(v);
    umount(MNT)?;
    umount(base)?;
    img.cycle()?;
    println!("CANOPY_NATIVE remount");
    mount(&node, base, "btrfs", "subvolid=5")?;
    mount(&node, MNT, "btrfs", "subvol=@userdata")?;
    let top = Fd::root(base)?;
    let data = Fd::root(MNT)?;
    if top.dir(DATA)?.info()?.uuid != data.info()?.uuid {
        return Err(bad("remounted source identity"));
    }
    key_status(&data, &id, 1)?;
    key_status(&data, &other, 1)?;
    first.add(&data)?;
    key_status(&data, &id, 2)?;
    key_status(&data, &other, 1)?;
    check(data.dir("device")?.reader("安卓测试.txt")?, &sample)?;
    second.add(&data)?;
    key_status(&data, &other, 2)?;
    check(
        data.dir("credential")?.reader("安卓测试.txt")?,
        b"generation two",
    )?;
    let v = Volume::open(top, Some(data), true)?;
    let (s, restored_info) = v.snapshot(&name)?;
    if restored_info.uuid != snap.uuid {
        return Err(bad("snapshot identity changed"));
    }
    check(s.dir("credential")?.reader("安卓测试.txt")?, &sample)?;
    let clone = v.top.dir("clone")?;
    check(clone.dir("device")?.reader("安卓测试.txt")?, &sample)?;
    check(clone.dir("credential")?.reader("安卓测试.txt")?, &sample)?;
    let denied = s
        .dir("credential")?
        .create("denied")
        .err()
        .and_then(|e| e.raw_os_error());
    if denied != Some(libc::EROFS) {
        return Err(bad("expected read-only snapshot"));
    }
    drop(clone);
    drop(s);
    v.delete_snapshot(&name, &hex(&snap.uuid))?;
    drop(v);
    umount(MNT)?;
    umount(base)?;
    let dm = img.finish()?;
    Ok(
        json!({"mount":MNT,"kernel":fs::read_to_string("/proc/sys/kernel/osrelease")?.trim(),
        "experimental_fscrypt":true,"key_lifecycle_verified":true,"fs":"btrfs","standard_v2_roundtrip":true,
        "android_iv_ino_lblk_64_accepted":profile.is_ok(),"android_iv_ino_lblk_64_errno":profile_errno,
        "dm_default_key_tested":dm,"wrapped_key_tested":false,"hardware_inline_tested":false,"two_synthetic_keys":true,
        "snapshot_after_remount":true,"writable_clone":true,"read_only_errno":denied,
        "encrypted_file":{"logical":usage.logical,"referenced":usage.stored,
          "encrypted_extents":usage.encrypted_extents,"extents":usage.extents,"encoded":usage.encoded,"methods":usage.methods}}),
    )
}
