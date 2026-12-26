// SPDX-License-Identifier: GPL-2.0-only
//! Host-only conversion of bounded synthetic images. Output must be new.
#[path = "../native/src/preboot/sparse.rs"]
mod sparse;
use std::{
    env,
    fs::{File, OpenOptions},
    io::{Error, Read, Result, Write},
    os::unix::fs::OpenOptionsExt,
};

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [op, src, dst] = args.as_slice() else {
        return Err(Error::other("ram_image pack|unpack SRC NEW_DST"));
    };
    let input = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(src)?;
    if !input.metadata()?.is_file() {
        return Err(Error::other("expected regular input file"));
    }
    let output = || {
        OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .mode(0o600)
            .open(dst)
    };
    if op == "pack" {
        let bytes = sparse::pack(&input)?;
        let mut out = output()?;
        out.write_all(&bytes)?;
        out.sync_all()
    } else if op == "unpack" {
        let mut bytes = Vec::new();
        input
            .take(sparse::ROOM as u64 + 1)
            .read_to_end(&mut bytes)?;
        let out = output()?;
        sparse::unpack(&bytes, &out)?;
        out.sync_all()
    } else {
        Err(Error::other("expected pack or unpack"))
    }
}
