// SPDX-License-Identifier: GPL-2.0-only
//! Materialize a received Canopy private snapshot as ordinary user files on Linux.
//! Both the Linux example and isolated restore test use exactly this code.
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Error, Result},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::Path,
};

fn visible(name: &str) -> Result<String> {
    let bad = || Error::other("expected a Canopy file name");
    let encoded = name.strip_prefix("f-").ok_or_else(bad)?;
    if encoded.is_empty()
        || encoded.len() > 224
        || !encoded.len().is_multiple_of(2)
        || !encoded
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err(bad());
    }
    let data = (0..encoded.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&encoded[i..i + 2], 16).map_err(|_| bad()))
        .collect::<Result<Vec<_>>>()?;
    let value = String::from_utf8(data).map_err(|_| bad())?;
    if value == "." || value == ".." || value.contains('/') || value.chars().any(char::is_control) {
        return Err(bad());
    }
    Ok(value)
}

pub fn copy_files(source: &Path, destination: &Path) -> Result<(usize, u64)> {
    if !source.symlink_metadata()?.is_dir() {
        return Err(Error::other("expected a received directory"));
    }
    let mut files = Vec::new();
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        if files.len() >= 256 || !entry.file_type()?.is_file() {
            return Err(Error::other("unexpected Canopy directory layout"));
        }
        let name = visible(
            entry
                .file_name()
                .to_str()
                .ok_or_else(|| Error::other("bad name"))?,
        )?;
        let input = File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(entry.path())?;
        let info = input.metadata()?;
        if !info.is_file() || info.len() > 96 << 20 {
            return Err(Error::other("unexpected file size or type"));
        }
        files.push((input, name, info.len()));
    }
    // No overwrites or changes to the received subvolume. On I/O failure
    // leave the new, private destination for inspection and return an error.
    fs::DirBuilder::new().mode(0o700).create(destination)?;
    let mut total = 0;
    for (reader, name, length) in &mut files {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(destination.join(&*name))?;
        let written = io::copy(reader, &mut file)?;
        if written != *length {
            return Err(Error::other("file changed during export"));
        }
        file.sync_all()?;
        total += written;
    }
    File::open(destination)?.sync_all()?;
    Ok((files.len(), total))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decode_only_the_flat_volume_namespace() {
        assert_eq!(visible("f-e695b0e68dae2e747874").unwrap(), "数据.txt");
        for name in [
            "file", "f-", "f-0", "f-FE", "f-ff", "f-00", "f-2e", "f-2e2e", "f-2f", "f-610a62",
        ] {
            assert!(visible(name).is_err(), "{name}");
        }
    }
}
