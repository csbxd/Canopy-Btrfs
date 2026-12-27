// SPDX-License-Identifier: GPL-2.0-only
//! RMX3701 read-only host collector. An already-authorized ADB shell must be
//! able to read the two geometry prefixes and the kernel segment counters.
//! No privilege changes. Only aggregate counts are written to the report.
use canopy::split::*;
use serde_json::{Value, json};
use std::{
    env,
    io::{self, Write},
    process::{Command, Stdio},
};

const SCRIPT: &str = r#"
set -eu
[ "$(getprop ro.product.model)" = RMX3701 ]
[ "$(getprop ro.build.display.id)" = 'RMX3701_16.0.5.1310(EX01)' ]
[ "$(uname -r)" = 5.10.276-android12-9-o-ds ]
[ "$(readlink -f /dev/block/bootdevice/by-name/userdata)" = /dev/block/sda14 ]
mapper=$(readlink -f /dev/block/mapper/userdata)
case "$mapper" in /dev/block/dm-[0-9]*) ;; *) exit 2 ;; esac
number=${mapper#/dev/block/dm-}
case "$number" in ''|*[!0-9]*) exit 3 ;; esac
[ -b "$mapper" ]
[ "$(awk '$2=="/data" {print $1, $3}' /proc/1/mounts)" = "$mapper f2fs" ]
dm=/sys/class/block/dm-$number
[ "$(cat "$dm/dm/name")" = userdata ]
[ "$(ls -1 "$dm/slaves")" = sda14 ]
[ "$(cat "$dm/size")" = "$(cat /sys/class/block/sda14/size)" ]
[ "$(cat /sys/class/block/sda14/start)" = 29005664 ]
[ "$(cat /sys/class/block/sda14/size)" = 1962666104 ]
[ "$(cat /sys/class/block/sda14/alignment_offset)" = 0 ]
[ "$(stat -f -c %t /data)" = f2f52010 ]
[ "$(awk '$2 == "/data" {print $1, $3, $5 ~ /(^|,)resize(,|$)/}' /vendor/etc/fstab.qcom)" = "/dev/block/bootdevice/by-name/userdata f2fs 1" ]
grep -qw btrfs /proc/filesystems
cat /sys/class/block/sda/size /sys/class/block/sda/queue/logical_block_size /sys/class/block/sda/queue/physical_block_size /sys/class/block/sda/queue/optimal_io_size
stat -f -c '%S %b %f %a' /data
# Stop before the UUID at offset 108. Read geometry only, never the backing disk.
toybox od -An -v -tx4 -j 1024 -N 96 "$mapper"
toybox od -An -v -tx4 -j 5120 -N 96 "$mapper"
echo SEGMENTS
cat "/proc/fs/f2fs/dm-$number/segment_info"
[ "$(readlink -f /dev/block/mapper/userdata)" = "$mapper" ]
[ "$(awk '$2=="/data" {print $1, $3}' /proc/1/mounts)" = "$mapper f2fs" ]
"#;

fn report(raw: &str) -> Option<Value> {
    let tokens = raw.split_ascii_whitespace().collect::<Vec<_>>();
    if tokens.len() != 8 + 2 * 24 {
        return None;
    }
    let mut n = [0u64; 8];
    for (dst, src) in n.iter_mut().zip(&tokens) {
        *dst = src.parse().ok()?;
    }
    let [
        disk,
        logical,
        physical,
        optimal,
        unit,
        blocks,
        free,
        available,
    ] = n;
    if [disk, logical, physical, optimal] != [1_991_671_808, BLOCK, BLOCK, 524_288] {
        return None;
    }
    // All 24 words, including the main area start, must match in both copies.
    let expect = [
        0xf2f52010,
        0x00100001,
        12,
        0,
        12,
        9,
        1,
        1,
        0,
        (SIZE / BLOCK) as u32,
        0,
        478107,
        479165,
        2,
        36,
        84,
        936,
        478107,
        512,
        512,
        1536,
        19968,
        62976,
        542208,
    ];
    for (token, word) in tokens[8..].iter().zip(expect.iter().cycle()) {
        if token.len() != 8 || u32::from_str_radix(token, 16).ok()? != *word {
            return None;
        }
    }
    let plan = preview(unit, blocks, free, available)?;
    Some(json!({
        "kind":"measured-unsplit-profile-v1",
        "profile":PROFILE, "kernel":"5.10.276-android12-9-o-ds",
        "systemData":"f2fs", "fstabResize":true, "btrfsDriver":true,
        "diskSectors512":disk, "startSectors512":START/512, "userdataSectors512":SIZE/512,
        "singleSlave":true, "mapperSectors512":SIZE/512, "postPartitionSectors512":disk-END/512,
        "logicalBytes":logical, "physicalBytes":physical, "optimalBytes":optimal,
        "superblockGeometry":{"matchingPrefixBytes":96, "copies":2,"blockCount":SIZE/BLOCK,
            "blockBytes":BLOCK, "sectionBytes":SECTION, "segment0Block":512,
            "mainStartBlock":542208,"mainSegments":478107, "remainderBlocks":SIZE/BLOCK%512},
        "statfs":{"unit":unit,"blocks":blocks,"free":free,"available":available},
        "preview":{"reserveBytes":RESERVE, "maxGiB":plan["rows"].as_array()?.len()-1, "tailBytes":TAIL},
        "partitionWrites": false, "reboots": 0
    }))
}
fn main() -> io::Result<()> {
    let serial = env::var("ADB_SERIAL")
        .map_err(|_| io::Error::other("select the authorized RMX3701 via ADB_SERIAL"))?;
    if serial.is_empty() || env::args().len() != 1 {
        return Err(io::Error::other("expected only ADB_SERIAL"));
    }
    let mut child = Command::new("adb")
        .args(["-s", &serial, "shell", "-T", "sh", "-s"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let sent = child.stdin.take().unwrap().write_all(SCRIPT.as_bytes());
    let result = child.wait_with_output()?;
    if sent.is_ok()
        && result.status.success()
        && let Ok(raw) = std::str::from_utf8(&result.stdout)
        && let Some(value) = sampled(raw)
    {
        println!("{}", serde_json::to_string_pretty(&value)?);
        return Ok(());
    }
    Err(io::Error::other(
        "profile/geometry mismatch or insufficient read access",
    ))
}

#[test]
fn geometry_is_not_inferred_from_one_copy() {
    let size = "1991671808 4096 4096 524288 4096 245332751 240002380 239969612";
    let sb = "f2f52010 00100001 0000000c 00000000 0000000c 00000009 00000001 00000001 00000000 0e9f7d0f 00000000 00074b9b 00074fbd 00000002 00000024 00000054 000003a8 00074b9b 00000200 00000200 00000600 00004e00 0000f600 00084600";
    let ok = format!("{size} {sb} {sb}");
    let r = report(&ok).unwrap();
    assert_eq!(r["preview"]["maxGiB"], 883);
    assert_eq!(r["postPartitionSectors512"], 40);
    assert!(report(&ok.replacen("00084600", "00084601", 1)).is_none());
    assert!(report(&ok.replace("0e9f7d0f", "0e9f7d0e")).is_none());
    assert!(report(&format!("{size} {sb}")).is_none());
    assert!(report(&format!("{ok} extra")).is_none());
}

const MAIN: usize = 478_107;
fn counts(raw: &str, length: usize) -> Option<Vec<u16>> {
    let mut lines = raw.lines();
    if lines.next()? != "format: segment_type|valid_blocks"
        || lines.next()? != "segment_type(0:HD, 1:WD, 2:CD, 3:HN, 4:WN, 5:CN)"
    {
        return None;
    }
    let mut segments = Vec::with_capacity(length);
    for line in lines {
        let mut words = line.split_ascii_whitespace();
        if segments.len() >= length || words.next()?.parse::<usize>().ok()? != segments.len() {
            return None;
        }
        for _ in 0..10.min(length - segments.len()) {
            let (kind, valid) = words.next()?.split_once('|')?;
            let n = valid.parse::<u16>().ok()?;
            if kind.parse::<u8>().ok()? > 5 || n > 512 {
                return None;
            }
            segments.push(n);
        }
        if words.next().is_some() {
            return None;
        }
    }
    (segments.len() == length).then_some(segments)
}

// free_segment_range starts at MAIN_SEGS - sections_removed on this kernel.
// Sample the *main area*, not simply the last k GiB of the raw device.
// segment_info is live, may race writers and is not proof of shrinkability.
fn sampled(raw: &str) -> Option<Value> {
    let (header, body) = raw.split_once("SEGMENTS\n")?;
    let mut row = report(header)?;
    let segments = counts(body, MAIN)?;
    let max = row["preview"]["maxGiB"].as_u64()?;
    row["segmentSample"] = rollup(&segments, max)?;
    Some(row)
}

fn rollup(segments: &[u16], max: u64) -> Option<Value> {
    if segments.len() != MAIN {
        return None;
    }
    let mut ranges = Vec::new();
    let (mut high, mut occupied, mut valid) = (MAIN, 0u64, 0u64);
    for k in 0..=max {
        let layout = Layout::new(k)?;
        let removed = ((SIZE - layout.projected_f2fs()) / SECTION) as usize;
        let low = MAIN.checked_sub(removed)?;
        let previous = valid;
        for &blocks in segments.get(low..high)? {
            occupied += u64::from(blocks != 0);
            valid += u64::from(blocks);
        }
        high = low;
        // Record only aggregate changes and presets. An omitted GiB step has
        // exactly the same counts as the preceding recorded step.
        if valid != previous || [0, 1, 32, 64, 128, 256, 512, 768, max].contains(&k) {
            ranges.push(
                json!({"btrfsGiB":k,"sections":removed,"nonempty":occupied,"validBlocks":valid}),
            );
        }
    }
    Some(
        json!({"source":"F2FS segment_info","atomic":false,"segmentsRead":MAIN,
        "granularityGiB":1,"omitted":"unchanged counts from previous step",
        "validBlocks":segments.iter().map(|n|u64::from(*n)).sum::<u64>(),"ranges":ranges}),
    )
}
#[test]
fn require_all_segment_rows_in_order() {
    let header =
        "format: segment_type|valid_blocks\nsegment_type(0:HD, 1:WD, 2:CD, 3:HN, 4:WN, 5:CN)\n";
    let raw = format!("{header}0   0|0   1|2 2|0 3|512 4|0 5|0 2|0 1|10 1|1 2|8\n10    1|7\n");
    assert_eq!(
        counts(&raw, 11).unwrap(),
        [0, 2, 0, 512, 0, 0, 0, 10, 1, 8, 7]
    );
    for bad in [
        raw.replace("512", "513"),
        raw.replace("3|512", "6|1"),
        raw.replace("10    1", "9    1"),
        raw.replace(" 1|7", " "),
        raw.replace(" 2|8", " "),
        format!("{raw}11  1|1"),
    ] {
        assert!(counts(&bad, 11).is_none());
    }
}

#[test]
fn tail_counts_use_main_area_rounding_and_record_every_change() {
    let mut v = vec![0; MAIN];
    v[MAIN - 513] = 8;
    v[MAIN - 514] = 512;
    v[MAIN - 1025] = 33;
    v[0] = 91;
    let r = rollup(&v, 4).unwrap();
    assert_eq!(r["ranges"][1]["validBlocks"], 8);
    assert_eq!(r["ranges"][2]["btrfsGiB"], 2);
    assert_eq!(r["ranges"][2]["validBlocks"], 553);
    assert_eq!(r["ranges"][2]["nonempty"], 3);
    assert_eq!(r["ranges"][3]["btrfsGiB"], 4);
    assert_eq!(r["ranges"][3]["validBlocks"], 553);
    assert_eq!(r["validBlocks"], 644);
    assert!(rollup(&v, 904).is_none());
    assert!(rollup(&v[1..], 4).is_none());
}
