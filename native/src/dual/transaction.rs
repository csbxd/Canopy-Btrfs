// SPDX-License-Identifier: GPL-2.0-only
//! Journal first, shrink donor, verify durable size, then publish boundaries.
//! Never extend a receiver in the old boot.
use super::*;
use canopy::extent_record::{Bytes, MAX_GIB, Vote, locations, vote};
use canopy::split::{GIB, RESERVE, SIZE};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;

#[repr(align(4096))]
struct Sector([u8; 4096]);

fn marker_device(k: u32, write: bool) -> Result<(File, [u64; 3])> {
    let path = if k == 0 { RAW } else { pool_map::pool_path()? };
    let bytes = if k == 0 {
        SIZE
    } else {
        SIZE - Layout::new(k.into()).unwrap().f2fs_bytes()
    };
    let d = fs::OpenOptions::new()
        .read(true)
        .write(write)
        .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECT | libc::O_DSYNC)
        .open(path)?;
    let mut actual = 0u64;
    // SAFETY: BLKGETSIZE64 receives one u64 on a fixed partition, never the disk.
    sys(unsafe { libc::ioctl(d.as_raw_fd(), 0x80081272u32 as _, &mut actual) })?;
    require(actual == bytes, "wrong end region")?;
    let offsets = locations(bytes).ok_or_else(|| bad("no reserved area"))?;
    Ok((d, offsets))
}

fn records(f: &File, offsets: &[u64; 3]) -> Result<[Bytes; 3]> {
    let mut data = [[0u8; 64]; 3];
    let mut block = Sector([0; 4096]);
    for (row, offset) in data.iter_mut().zip(offsets) {
        f.read_exact_at(&mut block.0, *offset)?;
        row.copy_from_slice(&block.0[..64]);
    }
    Ok(data)
}

pub fn read_vote(k: u32) -> Result<Vote> {
    let (f, offsets) = marker_device(k, false)?;
    Ok(vote(&records(&f, &offsets)?))
}

fn authorize_markers(old: u32, b: Boundary, dm: &str) -> Result<()> {
    let donor = old.max(b.active);
    let want = Layout::new(donor.into()).unwrap();
    require(
        profile::expected(donor) * BLOCK <= want.f2fs_bytes(),
        "donor overrun",
    )?;
    profile::confirm_size(dm, donor, true)?;
    if old > 0 {
        // Same physical pool, but Btrfs's recorded length must already fit
        // inside BOTH the proposed and original mapping.
        let current = load(TXN)?;
        let id = pool::uuid(string(&current, "uuid")?)?;
        let mut m = pool_map::Mapping::open(true)?;
        let size = pool::super_size(&File::open(m.path())?, id)?;
        m.close()?;
        require(
            size == Some(u64::from(old.min(b.active)) * GIB),
            "unconfirmed Btrfs donor size",
        )?;
    }
    Ok(())
}

fn publish(p: &profile::Profile, b: Boundary) -> Result<()> {
    require(
        b.previous == p.k && b.sequence == p.seq + 1,
        "out-of-sequence handoff",
    )?;
    authorize_markers(p.k, b, &p.dm)?;
    let (f, offsets) = marker_device(p.k, true)?;
    let prior = records(&f, &offsets)?;
    let permitted = match vote(&prior) {
        Vote::Original => p.k == 0 && b == Boundary::first(),
        Vote::Selected(prev, true) => prev.active == p.k && prev.sequence == p.seq,
        _ => false,
    };
    require(permitted, "boundary changed since preparation")?;
    let mut frame = Sector([0; 4096]);
    let bytes = b.encode().ok_or_else(|| bad("invalid target"))?;
    frame.0[..64].copy_from_slice(&bytes);
    // No range visible to the live, verified F2FS allocator or Btrfs
    // device contains these offsets. Flush and read back each separate copy.
    for (i, offset) in offsets.iter().enumerate() {
        f.write_all_at(&frame.0, *offset)?;
        f.sync_all()?;
        require(records(&f, &offsets)?[i] == bytes, "marker writeback")?;
    }
    require(records(&f, &offsets)? == [bytes; 3], "incomplete publish")?;
    Ok(())
}

fn shrink_android(p: &profile::Profile, to: u32) -> Result<()> {
    use canopy::split::SECTION;
    let current = Layout::new(p.k.into()).unwrap();
    let after = Layout::new(to.into()).unwrap();
    let required = current.projected_f2fs() - after.projected_f2fs() + RESERVE + SIZE % SECTION;
    require(
        after.f2fs_bytes() < current.f2fs_bytes() && p.free >= required,
        "insufficient Android reserve",
    )?;
    let root = File::open("/data")?;
    sys(unsafe { libc::syncfs(root.as_raw_fd()) })?;
    let (old, free) = profile::stats()?;
    require(
        old == profile::expected(p.k) && free >= required,
        "capacity changed",
    )?;
    profile::confirm_size(&p.dm, p.k, true)?;
    let blocks = after.f2fs_bytes() / SECTION * (SECTION / BLOCK);
    require(
        blocks < old
            && (old - blocks) / (SECTION / BLOCK)
                == (old - profile::expected(to)) / (SECTION / BLOCK),
        "inexact resize prediction",
    )?;
    // SAFETY: original F2FS_IOC_RESIZE_FS, absolute aligned __u64 blocks.
    // The kernel alone evacuates sections or rejects the shrink.
    sys(unsafe { libc::ioctl(root.as_raw_fd(), 0x4008f510 as _, &blocks) })?;
    sys(unsafe { libc::syncfs(root.as_raw_fd()) })?;
    require(
        profile::stats()?.0 == profile::expected(to),
        "unexpected post-shrink size",
    )?;
    super::settle(&p.dm, to)?;
    Ok(())
}

fn before_reboot(p: &profile::Profile, b: Boundary, uuid: &str) -> Result<Value> {
    let mut intent = json!({"phase":"prepared","seq":b.sequence,"old":p.k,"target":b.active,
        "uuid":uuid,"boot":text("/proc/sys/kernel/random/boot_id")?});
    save(TXN, &intent)?;
    if p.k < b.active {
        shrink_android(p, b.active)?;
    } else {
        let mut receipt = load(READY)?;
        pool::mounted(&mut receipt, false, |v| {
            let free = v.top.space()?.available;
            let removed = u64::from(p.k - b.active) * GIB;
            require(
                free >= removed + GIB,
                "insufficient space to relocate Btrfs data",
            )?;
            pool::resize(&v.top, b.active)
        })?;
    }
    intent["phase"] = json!("shrunk");
    save(TXN, &intent)?;
    publish(p, b)?;
    intent["phase"] = json!("published");
    save(TXN, &intent)?;
    Ok(json!({"status":"reboot-required","from":p.k,"target":b.active,"sequence":b.sequence}))
}

pub fn stage(expected: u32, seq: u64, to: u32, initial: bool) -> Result<Value> {
    require(
        to != expected && (1..=MAX_GIB).contains(&to) && !Path::new(TXN).try_exists()?,
        "invalid size or pending change",
    )?;
    let p = profile::inspect()?;
    profile::eligible(&p)?;
    require(p.seq == seq && p.k == expected, "stale capacity request")?;
    if initial {
        require(
            expected == 0
                && seq == 0
                && to == 256
                && !Path::new(READY).try_exists()?
                && read_vote(0)? == Vote::Original
                && p.observer["rows"][256][1] == 0,
            "not initial provisioning",
        )?;
        let id = text(&format!("{BASE}/provision-id"))?;
        pool::uuid(&id)?;
        return before_reboot(&p, Boundary::first(), &id);
    }
    require(expected > 0, "cannot provision from an app request")?;
    let mut state = ready(&p)?;
    let current = Boundary {
        sequence: p.seq,
        active: p.k,
        previous: p.prev,
    };
    let b = current
        .successor(to)
        .ok_or_else(|| bad("invalid capacity"))?;
    if to > p.k {
        let required = u64::from(to - p.k) * GIB + RESERVE + SIZE % canopy::split::SECTION;
        require(p.free >= required, "insufficient Android reserve")?;
    }
    pool::mounted(&mut state, false, |v| {
        if to < p.k {
            require(
                v.top.space()?.available >= (u64::from(p.k - to) + 1) * GIB,
                "insufficient space to relocate Btrfs data",
            )?;
        }
        let health = v.top.health()?;
        require(
            health["deviceErrors"]
                .as_object()
                .is_some_and(|h| h.len() == 5 && h.values().all(|n| n == 0)),
            "Btrfs counters need review",
        )?;
        v.top.sync_fs()
    })?;
    let result = before_reboot(&p, b, string(&state, "uuid")?);
    if result.is_err() {
        let _ = cancel_unstarted(&p);
    }
    result
}

/// Only discard an interrupted *preparation*. Never use this path for a
/// partially published record or for a donor that has changed size.
pub fn cancel_unstarted(p: &profile::Profile) -> Result<bool> {
    if p.k == 0 || !Path::new(TXN).try_exists()? {
        return Ok(false);
    }
    let attempted = load(TXN)?;
    if attempted["phase"] != "prepared"
        || attempted["old"] != p.k
        || p.seq.checked_add(1).is_none_or(|s| attempted["seq"] != s)
    {
        return Ok(false);
    }
    let mut state = load(READY)?;
    binding(&state, p)?;
    require(
        state["phase"] == "ready" && state["uuid"] == attempted["uuid"],
        "unmatched preparation",
    )?;
    let before = Boundary {
        sequence: p.seq,
        previous: p.prev,
        active: p.k,
    };
    let planned = attempted["target"]
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .and_then(|n| before.successor(n))
        .ok_or_else(|| bad("unknown requested layout"))?;
    let Vote::Selected(live, unanimous) = read_vote(p.k)? else {
        return Ok(false);
    };
    require(live == before && unanimous, "ambiguous handoff")?;
    profile::confirm_size(&p.dm, p.k, true)?;
    let front = profile::stats()?.0 * BLOCK;
    let back = pool::mounted(&mut state, false, |v| {
        let health = v.top.health()?;
        require(
            health["deviceErrors"]
                .as_object()
                .is_some_and(|h| h.len() == 5 && h.values().all(|n| n == 0)),
            "review device errors",
        )?;
        Ok(v.top.space()?.total)
    })?;
    require(
        canopy::extent_record::untouched(live, planned, front, back, unanimous),
        "donor was modified, retaining state",
    )?;
    // Atomic rename retains the original intent for diagnosis.
    fs::rename(TXN, format!("{BASE}/cancelled.json"))?;
    File::open(BASE)?.sync_all()?;
    Ok(true)
}
