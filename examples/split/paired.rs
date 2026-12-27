// SPDX-License-Identifier: GPL-2.0-only
//! In-memory guest only. The mock disk and both headers are generated from
//! constants; no input from a handset and no externally supplied disk path.
use super::*;
use canopy::{
    extent_record::{Boundary, crc32, locations},
    pool_map::{Mapping, inspect},
    split::{GIB, START},
};
const DISK: u64 = 1_991_671_808 * 512;
const FRONT: &str = "/dev/loop0p14";
const TAIL: &str = "/dev/loop0p15";

fn pack_into(f: &File, seed: &str, offset: u64, limit: u64) -> Result<()> {
    let data = fs::read(seed)?;
    check(
        !data.is_empty() && data.len().is_multiple_of(4104) && data.len() < 8 << 20,
        "seed",
    )?;
    for chunk in data.as_chunks::<4104>().0 {
        let pos = u64::from_le_bytes(chunk[..8].try_into().unwrap());
        check(pos.is_multiple_of(BLOCK) && pos < limit, "seed extent")?;
        f.write_all_at(&chunk[8..], offset + pos)?;
    }
    f.sync_all()
}
fn mock() -> Result<File> {
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open("/lab/whole")?;
    check(f.metadata()?.is_file(), "VM regular file")?;
    f.set_len(DISK)?;
    let last = DISK / BLOCK - 1;
    let mut pmbr = [0u8; 4096];
    pmbr[450] = 0xee;
    pmbr[454..458].copy_from_slice(&1u32.to_le_bytes());
    pmbr[458..462].copy_from_slice(&(last as u32).to_le_bytes());
    pmbr[510..512].copy_from_slice(&[0x55, 0xaa]);
    f.write_all_at(&pmbr, 0)?;
    let mut entries = [0u8; 4096];
    let entry = &mut entries[13 * 128..14 * 128];
    entry[..16].copy_from_slice(&[
        0xaf, 0x3d, 0xc6, 0x0f, 0x83, 0x84, 0x72, 0x47, 0x8e, 0x79, 0x3d, 0x69, 0xd8, 0x47, 0x7d,
        0xe4,
    ]);
    entry[16..32].copy_from_slice(&[0x71; 16]);
    entry[32..40].copy_from_slice(&(START / BLOCK).to_le_bytes());
    entry[40..48].copy_from_slice(&((START + SIZE) / BLOCK - 1).to_le_bytes());
    for (i, c) in b"userdata".iter().enumerate() {
        entry[56 + i * 2] = *c;
    }
    for (here, alt, at) in [(1, last, 2), (last, 1, last - 4)] {
        let mut header = [0u8; 4096];
        header[..8].copy_from_slice(b"EFI PART");
        for (pos, n) in [
            (8, 0x10000u32),
            (12, 92),
            (80, 32),
            (84, 128),
            (88, crc32(&entries)),
        ] {
            header[pos..pos + 4].copy_from_slice(&n.to_le_bytes());
        }
        for (pos, n) in [(24, here), (32, alt), (40, 6), (48, last - 5), (72, at)] {
            header[pos..pos + 8].copy_from_slice(&n.to_le_bytes());
        }
        header[56..72].copy_from_slice(&[0x39; 16]);
        let sum = crc32(&header[..92]);
        header[16..20].copy_from_slice(&sum.to_le_bytes());
        f.write_all_at(&entries, at * BLOCK)?;
        f.write_all_at(&header, here * BLOCK)?;
    }
    pack_into(&f, "/lab/canopy-synthetic-only", START, SIZE)?;
    Ok(f)
}

fn scan(f: &File, k: u32) -> Result<File> {
    check(
        f.metadata()?.is_file() && f.metadata()?.len() == DISK,
        "unmatched VM disk",
    )?;
    let dev = OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/loop0")?;
    let mut cfg = [0u64; 38];
    cfg[0] = f.as_raw_fd() as u64 | BLOCK << 32;
    cfg[7] = (4u64 | 8) << 32;
    // SAFETY: 304-byte Linux loop_config, autoclear and partition scan.
    sys(unsafe { libc::ioctl(dev.as_raw_fd(), 0x4c0a as _, cfg.as_ptr()) })?;
    let layout = Layout::new(u64::from(k)).unwrap();
    let size = fs::read_to_string("/sys/class/block/loop0p14/size")?;
    println!("CANOPY_PAIR requested={k} observed_sectors={}", size.trim());
    check(
        size.trim() == (layout.f2fs_bytes() / 512).to_string(),
        "front size",
    )?;
    if k == 0 {
        check(!Path::new(TAIL).exists(), "unexpected sibling")?;
    } else {
        check(inspect()?.0.active == k, "wrong active range")?;
    }
    Ok(dev)
}

fn record(f: &File, p: Boundary, count: usize, damage: bool) -> Result<()> {
    check(
        f.metadata()?.is_file() && f.metadata()?.len() == DISK,
        "not guest disk",
    )?;
    let mut buf = [0; 4096];
    buf[..64].copy_from_slice(&p.encode().unwrap());
    if damage {
        buf[48] ^= 1;
    }
    for offset in locations(SIZE).unwrap().into_iter().take(count) {
        f.write_all_at(&buf, START + offset)?;
        f.sync_all()?;
    }
    Ok(())
}

fn data(k: u32, shrink_to: Option<u32>) -> Result<u64> {
    mount(
        FRONT,
        "/data",
        "f2fs",
        "background_gc=off,nodiscard,reserve_root=32768,resgid=1065",
    )?;
    let marker = b"Android commit / test record\n".repeat(4096);
    if k == 0 {
        fs::write("/data/old", &marker)?;
    }
    check(fs::read("/data/old")? == marker, "Android lost record")?;
    let root = File::open("/data")?;
    sys(unsafe { libc::syncfs(root.as_raw_fd()) })?;
    let cached = File::open(FRONT)?;
    let _ = canopy::f2fs_check::checkpoints(&cached)?;
    check(
        read_sb(&cached)? == Layout::new(k.into()).unwrap().projected_f2fs() / BLOCK,
        "precheck SB",
    )?;
    if let Some(to) = shrink_to {
        let n = Layout::new(to.into()).unwrap().f2fs_bytes() / SECTION * (SECTION / BLOCK);
        // SAFETY: __u64 by reference on the test VM filesystem.
        sys(unsafe { libc::ioctl(root.as_raw_fd(), 0x4008f510 as _, &n) })?;
    }
    let need = shrink_to.unwrap_or(k);
    let goal = Layout::new(need.into()).unwrap().projected_f2fs() / BLOCK;
    fs::write("/data/commit", need.to_le_bytes())?;
    sys(unsafe { libc::syncfs(root.as_raw_fd()) })?;
    let (blocks, avail) = stats()?;
    println!(
        "CANOPY_PAIR expected={goal} actual={} available={avail}",
        blocks + 512
    );
    check(blocks + 512 == goal, "geometry drift")?;
    let user_budget = (478107u64 - 722 - (u64::from(need) * 512 + 1)) * 512;
    let live = canopy::f2fs_check::checkpoints(&cached)?;
    println!(
        "CANOPY_PAIR live_before_unmount={} packs={:?} expected={user_budget}",
        read_sb(&cached)?,
        live.map(|a| a.map(|u| u.user_blocks))
    );
    drop(cached);
    let direct = canopy::f2fs_check::direct(FRONT)?;
    let mut consistent = false;
    for i in 0..4 {
        let cp = canopy::f2fs_check::checkpoints(&direct)?;
        println!(
            "CANOPY_DIRECT {i} packs={:?}",
            cp.map(|x| x.map(|a| a.user_blocks))
        );
        if cp
            .iter()
            .all(|x| x.is_some_and(|p| p.user_blocks == user_budget && p.flags & 0x5818 == 0))
        {
            consistent = true;
            break;
        }
        fs::write("/data/settle", [i as u8])?;
        sys(unsafe { libc::syncfs(root.as_raw_fd()) })?;
    }
    check(consistent, "checkpoint budget did not converge")?;
    drop(direct);
    drop(root);
    unmount()?;
    let physical = File::open(FRONT)?;
    check(
        read_sb(&physical)? == goal && markers(&physical, "front")? == 2,
        "incomplete F2FS",
    )?;
    Ok(goal)
}

fn pool(n: u32, to: Option<u32>, first: bool) -> Result<()> {
    let mut mapped = Mapping::open(false)?;
    if first {
        check(
            n == 256 && inspect()?.0 == Boundary::first(),
            "wrong initial target",
        )?;
        if Path::new("/local/mkfs.btrfs").is_file() {
            let result = std::process::Command::new("/local/ld.so")
                .args([
                    "--library-path",
                    "/local",
                    "/local/mkfs.btrfs",
                    "--nodiscard",
                    "-s",
                    "4096",
                    "-n",
                    "16384",
                    "-d",
                    "single",
                    "-m",
                    "single",
                    "-O",
                    "^block-group-tree,free-space-tree,no-holes",
                    "-L",
                    "CANOPY_UFS",
                    mapped.path(),
                ])
                .status()?;
            check(result.success(), "guest mkfs failed")?;
        } else {
            let target = OpenOptions::new().write(true).open(mapped.path())?;
            pack_into(&target, "/lab/paired", 0, 256 * GIB)?;
        }
    }
    mount(
        mapped.path(),
        "/pool",
        "btrfs",
        "ssd,compress=zstd:3,nodiscard",
    )?;
    let marker = b"Btrfs commit / test record\n".repeat(4096);
    if first {
        fs::write("/pool/old", &marker)?;
    }
    check(fs::read("/pool/old")? == marker, "Btrfs lost record")?;
    let root = File::open("/pool")?;
    sys(unsafe { libc::syncfs(root.as_raw_fd()) })?;
    if let Some(target) = to {
        let mut args = [0; 4096];
        let arg = format!("{}G", target);
        args[8..8 + arg.len()].copy_from_slice(arg.as_bytes());
        sys(unsafe { libc::ioctl(root.as_raw_fd(), 0x50009403 as _, args.as_mut_ptr()) })?;
    }
    fs::write("/pool/commit", to.unwrap_or(n).to_le_bytes())?;
    sys(unsafe { libc::syncfs(root.as_raw_fd()) })?;
    let mut info = [0u8; 4096];
    info[..8].copy_from_slice(&1u64.to_le_bytes());
    sys(unsafe { libc::ioctl(root.as_raw_fd(), 0xd000941e_u32 as _, info.as_mut_ptr()) })?;
    let bytes = u64::from_le_bytes(info[32..40].try_into().unwrap());
    println!("CANOPY_PAIR btrfs_bytes={bytes}");
    check(bytes == u64::from(to.unwrap_or(n)) * GIB, "Btrfs size")?;
    drop(root);
    sys(unsafe { libc::umount2(c"/pool".as_ptr(), 0) })?;
    mapped.close()
}
pub(super) fn run() -> Result<Value> {
    check(
        std::process::id() == 1
            && fs::read("/proc/device-tree/compatible")?.starts_with(b"linux,dummy-virt\0"),
        "virt only",
    )?;
    let disk = mock()?;
    let first = Boundary::first();
    let next = first.successor(255).unwrap();
    let back = next.successor(256).unwrap();
    {
        let _hold = scan(&disk, 0)?;
        data(0, Some(256))?;
    }
    record(&disk, first, 3, false)?;
    {
        let _hold = scan(&disk, 256)?;
        data(256, None)?;
        pool(256, Some(255), true)?;
    }
    record(&disk, next, 1, false)?;
    {
        let _hold = scan(&disk, 256)?;
        check(
            inspect()? == (first, false) && Mapping::open(false).is_err(),
            "mixed transition not stopped",
        )?;
    }
    record(&disk, next, 3, false)?;
    {
        let _hold = scan(&disk, 255)?;
        data(255, None)?;
        pool(255, None, false)?;
        data(255, Some(256))?;
    }
    record(&disk, back, 3, false)?;
    {
        let _hold = scan(&disk, 256)?;
        data(256, None)?;
        pool(256, Some(256), false)?;
    }
    record(&disk, back, 1, true)?;
    {
        let _hold = scan(&disk, 256)?;
        check(
            inspect()? == (back, false) && Mapping::open(false).is_err(),
            "damaged transition not stopped",
        )?;
    }
    record(&disk, back, 3, false)?;
    {
        let _hold = scan(&disk, 256)?;
        data(256, None)?;
        pool(256, None, false)?;
    }
    Ok(
        json!({"kind":"paired-virtual-ufs","steps":[256,255,256],"retainedBoth":true,
        "mixedStopped":true,"damagedStopped":true,"offlineResizeTool":false}),
    )
}
