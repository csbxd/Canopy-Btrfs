// SPDX-License-Identifier: GPL-2.0-only
//! Read-only F2FS checkpoint framing, restricted to the measured 4 KiB profile.
//! Match both pack endpoints and their CRCs. This is not a full filesystem check.
use std::{
    fs::File,
    io::{self, Result},
    os::unix::fs::FileExt,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pack {
    pub version: u64,
    pub user_blocks: u64,
    pub valid_blocks: u64,
    pub flags: u32,
}
fn u32at(buf: &[u8], n: usize) -> u32 {
    u32::from_le_bytes(buf[n..n + 4].try_into().unwrap())
}
fn u64at(buf: &[u8], n: usize) -> u64 {
    u64::from_le_bytes(buf[n..n + 8].try_into().unwrap())
}

fn crc(data: &[u8; 4096], off: usize) -> u32 {
    // F2FS uses a little-endian CRC-32 initialized with F2FS_SUPER_MAGIC.
    let mut v = 0xf2f52010u32;
    for &b in data[..off].iter().chain(&data[off + 4..]) {
        v ^= u32::from(b);
        for _ in 0..8 {
            v = (v >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(v & 1));
        }
    }
    v
}
fn parse(b: &[u8; 4096]) -> Option<(Pack, u32)> {
    let off = u32at(b, 164) as usize;
    let length = u32at(b, 136);
    if !(192..=4092).contains(&off) || !(3..=512).contains(&length) || u32at(b, off) != crc(b, off)
    {
        return None;
    }
    let p = Pack {
        version: u64at(b, 0),
        user_blocks: u64at(b, 8),
        valid_blocks: u64at(b, 16),
        flags: u32at(b, 132),
    };
    (p.valid_blocks <= p.user_blocks && p.user_blocks != 0).then_some((p, length))
}
#[repr(align(4096))]
struct Aligned([u8; 4096]);

pub fn direct(path: &str) -> Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECT | libc::O_NOFOLLOW)
        .open(path)
}

pub fn geometry(f: &File, copy: u8) -> Result<[u8; 96]> {
    if copy > 1 {
        return Err(io::Error::other("bad copy index"));
    }
    let mut block = Aligned([0; 4096]);
    f.read_exact_at(&mut block.0, u64::from(copy) * 4096)?;
    Ok(block.0[1024..1120].try_into().unwrap())
}

fn pair(f: &File, start: u64) -> Result<Option<Pack>> {
    let mut buf = Aligned([0; 4096]);
    let b = &mut buf.0;
    f.read_exact_at(b, start * 4096)?;
    let Some((p, length)) = parse(b) else {
        return Ok(None);
    };
    f.read_exact_at(b, (start + u64::from(length) - 1) * 4096)?;
    Ok((parse(b) == Some((p, length))).then_some(p))
}
pub fn checkpoints(f: &File) -> Result<[Option<Pack>; 2]> {
    for copy in [0, 1] {
        let b = geometry(f, copy)?;
        if u32at(&b, 0) != 0xf2f52010
            || u32at(&b, 16) != 12
            || u32at(&b, 20) != 9
            || u32at(&b, 24) != 1
            || u32at(&b, 52) != 2
            || u32at(&b, 76) != 512
        {
            return Err(io::Error::other("unmatched F2FS checkpoint geometry"));
        }
    }
    Ok([pair(f, 512)?, pair(f, 1024)?])
}

#[test]
fn packed_checkpoint_length_and_crc() {
    let mut b = [0u8; 4096];
    for offset in [192usize, 4092] {
        b[164..168].copy_from_slice(&(offset as u32).to_le_bytes());
        b[136..140].copy_from_slice(&8u32.to_le_bytes());
        b[8..16].copy_from_slice(&1024u64.to_le_bytes());
        let c = crc(&b, offset);
        b[offset..offset + 4].copy_from_slice(&c.to_le_bytes());
        assert_eq!(parse(&b).unwrap().1, 8);
        b[3089] ^= 4;
        assert!(parse(&b).is_none());
        b[136..140].copy_from_slice(&513u32.to_le_bytes());
        let c = crc(&b, offset);
        b[offset..offset + 4].copy_from_slice(&c.to_le_bytes());
        assert!(parse(&b).is_none());
    }
    assert!(parse(&[0; 4096]).is_none());
}
