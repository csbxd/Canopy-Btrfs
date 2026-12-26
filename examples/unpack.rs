// SPDX-License-Identifier: GPL-2.0-only
//! Copy a received private subvolume to a new directory with readable names.
#[path = "../native/src/unpack.rs"]
mod unpack;
use std::{
    env,
    io::{Error, Result},
    path::PathBuf,
};

fn main() -> Result<()> {
    let args: Vec<PathBuf> = env::args_os().skip(1).map(PathBuf::from).collect();
    let [source, destination] = args.as_slice() else {
        return Err(Error::other("unpack RECEIVED_SUBVOLUME NEW_DIRECTORY"));
    };
    let (count, bytes) = unpack::copy_files(source, destination)?;
    println!("Recovered {count} files, {bytes} bytes.");
    Ok(())
}
