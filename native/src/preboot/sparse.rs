// SPDX-License-Identifier: GPL-2.0-only
//! Narrow Android sparse v1 transport for ONE synthetic block geometry. No
//! arbitrary block devices, fills, external references or implicit writes.
//! Skipped pages are holes in a newly created file, never an existing disk.
use std::{
    fs::File,
    io::{Error, ErrorKind, Result},
    os::unix::{fs::FileExt, io::AsRawFd},
};

pub const SIZE: u64 = 1_004_885_045_248;
pub const PAGE: usize = 4096;
pub const ROOM: usize = (8 << 20) - PAGE;
const PAGES: u32 = (SIZE / PAGE as u64) as u32;
const MAGIC: u32 = 0xed26ff3a;
const RAW: u32 = 0xcac1;
const HOLE: u32 = 0xcac3;

fn require(test: bool) -> Result<()> {
    if test {
        Ok(())
    } else {
        Err(Error::new(
            ErrorKind::InvalidData,
            "invalid Canopy lab image or transport limit",
        ))
    }
}
fn word(input: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(input[at..at + 4].try_into().unwrap())
}
fn header(out: &mut Vec<u8>, words: &[u32]) {
    for w in words {
        out.extend(w.to_le_bytes());
    }
}
fn verify(file: &File) -> Result<()> {
    let m = file.metadata()?;
    require(m.is_file() && m.len() == SIZE)?;
    let mut sb = [0u8; PAGE];
    file.read_exact_at(&mut sb, 65536)?;
    let u64at = |i| u64::from_le_bytes(sb[i..i + 8].try_into().unwrap());
    require(
        &sb[64..72] == b"_BHRfS_M"
            && &sb[299..310] == b"CANOPY_LAB\0"
            && u64at(48) == 65536
            && u64at(112) == SIZE
            && u64at(136) == 1
            && word(&sb, 144) == PAGE as u32
            && word(&sb, 148) == 16384
            && u64at(172) == 0
            && u64at(180) & !3 == 0
            // 0x361 from mkfs, plus COMPRESS_LZO and COMPRESS_ZSTD on first write.
            && u64at(188) & !0x379 == 0,
    )
}

fn seek(file: &File, pos: u64, how: libc::c_int) -> Result<u64> {
    // SAFETY: a live, regular file. All reads and writes use explicit offsets.
    let n = unsafe { libc::lseek(file.as_raw_fd(), pos as _, how) };
    if n >= 0 {
        require(n as u64 >= pos && n as u64 <= SIZE)?;
        Ok(n as u64)
    } else {
        let e = Error::last_os_error();
        if e.raw_os_error() == Some(libc::ENXIO) && how == libc::SEEK_DATA {
            Ok(SIZE)
        } else {
            Err(e)
        }
    }
}

pub fn pack(file: &File) -> Result<Vec<u8>> {
    verify(file)?;
    let mut out = Vec::new();
    header(
        &mut out,
        &[MAGIC, 1, 28 | 12 << 16, PAGE as u32, PAGES, 0, 0],
    );
    let mut pos = 0;
    let mut next = 0;
    let mut chunks = 0u32;
    let mut scanned = 0;
    while pos < SIZE {
        let start = seek(file, pos, libc::SEEK_DATA)?;
        if start == SIZE {
            break;
        }
        let end = seek(file, start, libc::SEEK_HOLE)?;
        require(end > start && start % PAGE as u64 == 0 && end % PAGE as u64 == 0)?;
        scanned += end - start;
        require(scanned <= 64 << 20)?;
        pos = start;
        let mut page = [0u8; PAGE];
        while pos < end {
            file.read_exact_at(&mut page, pos)?;
            let index = (pos / PAGE as u64) as u32;
            pos += PAGE as u64;
            if page.iter().all(|&b| b == 0) {
                continue;
            }
            if next < index {
                header(&mut out, &[HOLE, index - next, 12]);
                chunks += 1;
            }
            header(&mut out, &[RAW, 1, 12 + PAGE as u32]);
            out.extend(page);
            require(out.len() <= ROOM)?;
            next = index + 1;
            chunks += 1;
        }
    }
    if next < PAGES {
        header(&mut out, &[HOLE, PAGES - next, 12]);
        chunks += 1;
    }
    require(out.len() <= ROOM)?;
    out[20..24].copy_from_slice(&chunks.to_le_bytes());
    Ok(out)
}

fn walk(input: &[u8], mut page: impl FnMut(u64, &[u8]) -> Result<()>) -> Result<()> {
    require(
        (28..=ROOM).contains(&input.len())
            && word(input, 0) == MAGIC
            && word(input, 4) == 1
            && word(input, 8) == 28 | 12 << 16
            && word(input, 12) == PAGE as u32
            && word(input, 16) == PAGES
            && word(input, 24) == 0,
    )?;
    let mut at = 28;
    let mut next = 0u32;
    let mut hole = false;
    for _ in 0..word(input, 20) {
        require(at + 12 <= input.len())?;
        let kind = word(input, at);
        let count = word(input, at + 4);
        let total = word(input, at + 8);
        at += 12;
        require(count > 0 && count <= PAGES - next)?;
        match kind {
            HOLE => require(!hole && total == 12)?,
            RAW => {
                require(count == 1 && total == 12 + PAGE as u32 && at + PAGE <= input.len())?;
                let data = &input[at..at + PAGE];
                require(data.iter().any(|&b| b != 0))?;
                page(next as u64 * PAGE as u64, data)?;
                at += PAGE;
            }
            _ => return require(false),
        }
        hole = kind == HOLE;
        next += count;
    }
    require(next == PAGES && at == input.len())
}
pub fn unpack(input: &[u8], dest: &File) -> Result<()> {
    let m = dest.metadata()?;
    require(m.is_file() && m.len() == 0)?;
    walk(input, |_, _| Ok(()))?;
    dest.set_len(SIZE)?;
    walk(input, |off, bytes| dest.write_all_at(bytes, off))?;
    verify(dest)?;
    require(pack(dest)? == input)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_coverage_and_no_interpreted_extensions() {
        let mut bytes = Vec::new();
        header(
            &mut bytes,
            &[
                MAGIC,
                1,
                28 | 12 << 16,
                PAGE as u32,
                PAGES,
                3,
                0,
                HOLE,
                16,
                12,
                RAW,
                1,
                4108,
            ],
        );
        bytes.extend([1; PAGE]);
        header(&mut bytes, &[HOLE, PAGES - 17, 12]);
        let check = |s: &[u8]| {
            walk(s, |offset, page| {
                require(offset == 65536 && page == [1; PAGE])
            })
        };
        assert!(check(&bytes).is_ok());
        for i in 0..bytes.len() {
            assert!(check(&bytes[..i]).is_err());
        }
        for i in (0..52).chain(bytes.len() - 12..bytes.len()) {
            let mut damaged = bytes.clone();
            damaged[i] ^= 0x80;
            assert!(check(&damaged).is_err(), "offset {i}");
        }
        bytes.push(0);
        assert!(check(&bytes).is_err());
    }
}
