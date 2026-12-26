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
    let (node_bytes, sector_bytes) = root.geometry()?;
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
        json!({"carrier":"Btrfs","btrfs_sector_size":sector_bytes,"btrfs_node_size":node_bytes,"inner":"F2FS","mount":MNT,"offline_snapshot":snap.read_only,
        "new_and_old_versions_verified":true,"synthetic_fscrypt_v2_domains":2,
        "policy":"AES-256-XTS/AES-256-CTS, PAD_16 + IV_INO_LBLK_64",
        "hardware_wrapped_key_tested":false,"keymint_tested":false,
        "dm_default_key_tested":dm,"inner_controls":controls,
        "image_bytes":inner_size(),"page_size":unsafe{libc::sysconf(libc::_SC_PAGESIZE)},"file_extent_references":usage.extents,
        "referenced_extent_bytes":usage.stored,"encoded_logical_bytes":usage.encoded}),
    )
}

// Keep these controls on new files, under one ordinary v2 test policy.
// They are not Android's APK signature verification or an authenticity claim.
fn verity_digest(file: &Fd) -> Result<[u8; 32]> {
    let mut res = [0u8; 68];
    res[2..4].copy_from_slice(&64u16.to_le_bytes());
    // FS_IOC_MEASURE_VERITY, u16 algorithm, u16 capacity, flexible result.
    unsafe { file.ioctl(0xc0046686, &mut res) }?;
    if res[..4] != [1, 0, 32, 0] {
        return Err(bad("unexpected fs-verity digest metadata"));
    }
    Ok(res[4..36].try_into().unwrap())
}
struct Controls {
    clone_errno: Option<i32>,
    verity_errno: Option<i32>,
    digest: Option<[u8; 32]>,
}
impl Controls {
    fn prepare(dir: &Fd, sample: &[u8]) -> Result<Self> {
        let original = dir.reader("安卓测试.txt")?;
        let copy = dir.create("reflink.txt")?;
        let clone_errno = copy
            .reflink_from(&original)
            .err()
            .map(|e| e.raw_os_error().unwrap_or(-1));
        copy.sync_file()?;
        drop(copy);
        let mut sealed = dir.create("verified.bin")?;
        sealed.write_all(&sample[..192 << 10])?;
        sealed.sync_file()?;
        drop(sealed);
        let sealed = dir.reader("verified.bin")?;
        let mut arg = [0u8; 128];
        put32(&mut arg, 0, 1);
        put32(&mut arg, 4, 1);
        put32(&mut arg, 8, 4096);
        // FS_IOC_ENABLE_VERITY with version 1, SHA-256 and 4 KiB blocks.
        let enabled = unsafe { sealed.ioctl(0x40806685, &mut arg) };
        let verity_errno = enabled.err().map(|e| e.raw_os_error().unwrap_or(-1));
        let digest = if verity_errno.is_none() {
            Some(verity_digest(&sealed)?)
        } else {
            None
        };
        dir.sync_fs()?;
        Ok(Self {
            clone_errno,
            verity_errno,
            digest,
        })
    }
    fn check(&self, dir: &Fd, sample: &[u8]) -> Result<()> {
        if self.clone_errno.is_none() {
            check(dir.reader("reflink.txt")?, sample)?;
        }
        let sealed = dir.reader("verified.bin")?;
        if let Some(digest) = self.digest
            && verity_digest(&sealed)? != digest
        {
            return Err(bad("fs-verity measurement changed"));
        }
        check(sealed, &sample[..192 << 10])
    }
    fn result(&self) -> Value {
        json!({"reflink_same_policy":self.clone_errno.is_none(),"reflink_errno":self.clone_errno,
               "verity_enable_measure_reopen":self.digest.is_some(),"verity_errno":self.verity_errno})
    }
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
/// Verify ordinary rewrite, truncate, append and partial-update semantics on
/// a new throwaway encrypted file, including the state after a clean remount.
fn update_sample(phase: &str) -> Result<Vec<u8>> {
    let mut bytes = vec![0x51; 128 * 1024];
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open("/data/device/edits")?;
    println!("CANOPY_EDIT {phase} initial");
    file.write_all(&bytes)?;
    file.sync_all()?;
    let persist = |f: &mut File, expected: &[u8]| -> Result<()> {
        f.sync_all()?;
        f.rewind()?;
        let mut actual = Vec::new();
        f.read_to_end(&mut actual)?;
        if actual != expected {
            return Err(bad("live rewrite mismatch"));
        }
        Ok(())
    };
    if matches!(phase, "all" | "truncate") {
        println!("CANOPY_EDIT truncate and rewrite");
        file.set_len(0)?;
        file.sync_all()?;
        file.rewind()?;
        bytes.fill(0x52);
        file.write_all(&bytes)?;
        persist(&mut file, &bytes)?;
    }
    if matches!(phase, "all" | "middle") {
        println!("CANOPY_EDIT middle 4k replacement");
        file.seek(SeekFrom::Start(16384))?;
        bytes[16384..20480].fill(0x53);
        file.write_all(&bytes[16384..20480])?;
        persist(&mut file, &bytes)?;
    }
    if matches!(phase, "all" | "start") {
        println!("CANOPY_EDIT leading 4k replacement");
        file.rewind()?;
        bytes[..4096].fill(0x54);
        file.write_all(&bytes[..4096])?;
        persist(&mut file, &bytes)?;
    }
    if matches!(phase, "all" | "append") {
        println!("CANOPY_EDIT trim and append");
        file.set_len(32768)?;
        file.sync_all()?;
        file.seek(SeekFrom::End(0))?;
        bytes.truncate(32768);
        bytes.resize(131072, 0x55);
        file.write_all(&bytes[32768..])?;
        persist(&mut file, &bytes)?;
    }
    if matches!(phase, "all" | "full") {
        println!("CANOPY_EDIT whole rewrite");
        file.rewind()?;
        bytes.fill(0x56);
        file.write_all(&bytes)?;
        persist(&mut file, &bytes)?;
    }
    if phase == "stripes" {
        // Disjoint dirty ranges can still split the same old 128 KiB extent.
        // Flush the whole group once so ordered completions can overlap.
        bytes.resize(4 << 20, 0x55);
        for round in 0..4u8 {
            println!("CANOPY_EDIT scattered update {round}");
            bytes.fill(0x55 + round);
            file.rewind()?;
            file.write_all(&bytes)?;
            persist(&mut file, &bytes)?;
            for pos in (0..bytes.len()).step_by(4 * 4096) {
                file.seek(SeekFrom::Start(pos as u64))?;
                bytes[pos..pos + 4096].fill(round + (pos >> 16) as u8);
                file.write_all(&bytes[pos..pos + 4096])?;
            }
            persist(&mut file, &bytes)?;
        }
    }
    if phase == "bulk" {
        // Enough Zstd extents to span multiple leaves of both key types.
        bytes.resize(40 << 20, 0x67);
        file.rewind()?;
        file.write_all(&bytes)?;
        persist(&mut file, &bytes)?;
        let count = Fd::root("/data/device")?
            .reader("edits")?
            .measure()?
            .extents;
        if count < 300 {
            return Err(bad("need at least 300 extents in the bulk test"));
        }
        println!("CANOPY_EDIT shrinking {count} extents, then overwriting");
        file.set_len(16384)?;
        file.sync_all()?;
        bytes.truncate(16384);
        bytes.resize(256 << 10, 0x71);
        file.seek(SeekFrom::End(0))?;
        file.write_all(&bytes[16384..])?;
        persist(&mut file, &bytes)?;
    }
    if phase == "direct" {
        use std::os::unix::fs::OpenOptionsExt;
        let mut aligned = vec![0; bytes.len() + 4096];
        let off = aligned.as_ptr().align_offset(4096);
        let aligned = &mut aligned[off..off + bytes.len()];
        let mut direct = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_DIRECT)
            .open("/data/device/edits")?;
        // Avoid a compression-only fallback masking the encrypted I/O path.
        Fd::root("/data/device")?.reader("edits")?.property(None)?;
        for (n, chunk) in bytes.chunks_mut(4096).enumerate() {
            chunk.fill((n + 1) as u8);
        }
        aligned.copy_from_slice(&bytes);
        direct.write_all(aligned)?;
        persist(&mut file, &bytes)?;
        direct.sync_all()?;
        let usage = Fd::root("/data/device")?.reader("edits")?.measure()?;
        if usage.encrypted_extents == 0 || usage.encoded != 0 {
            return Err(bad("expected non-compressed encrypted data"));
        }
        direct.rewind()?;
        aligned.fill(0);
        direct.read_exact(aligned)?;
        if aligned != bytes {
            return Err(bad("O_DIRECT readback"));
        }
        println!("CANOPY_EDIT O_DIRECT request verified with buffered fallback");
    }
    drop(file);
    Ok(bytes)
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
    let mutation = [
        "all", "truncate", "middle", "start", "append", "full", "bulk", "direct", "stripes",
    ]
    .into_iter()
    .find(|name| Path::new(&format!("/lab/edits-{name}")).exists());
    let edited = mutation
        .map(update_sample)
        .transpose()
        .ctx("encrypted file update")?;
    let extra = Controls::prepare(&v.data.dir("device")?, &sample).ctx("advanced controls")?;
    println!("CANOPY_NATIVE controls {}", extra.result());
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
    extra
        .check(&data.dir("device")?, &sample)
        .ctx("active controls")?;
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
    extra
        .check(&s.dir("device")?, &sample)
        .ctx("snapshot controls")?;
    let clone = v.top.dir("clone")?;
    extra
        .check(&clone.dir("device")?, &sample)
        .ctx("clone controls")?;
    check(clone.dir("device")?.reader("安卓测试.txt")?, &sample)?;
    check(clone.dir("credential")?.reader("安卓测试.txt")?, &sample)?;
    if let Some(content) = edited {
        for dir in [&v.data, &s, &clone] {
            check(dir.dir("device")?.reader("edits")?, &content)?;
        }
        println!("CANOPY_EDIT verified remounted active, snapshot and clone");
    }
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
        "edit_case":mutation,"experimental_fscrypt":true,"additional_controls":extra.result(),"key_lifecycle_verified":true,"fs":"btrfs","standard_v2_roundtrip":true,
        "android_iv_ino_lblk_64_accepted":profile.is_ok(),"android_iv_ino_lblk_64_errno":profile_errno,
        "dm_default_key_tested":dm,"wrapped_key_tested":false,"hardware_inline_tested":false,"two_synthetic_keys":true,
        "snapshot_after_remount":true,"writable_clone":true,"read_only_errno":denied,
        "encrypted_file":{"logical":usage.logical,"referenced":usage.stored,
          "encrypted_extents":usage.encrypted_extents,"extents":usage.extents,"encoded":usage.encoded,"methods":usage.methods}}),
    )
}
