// SPDX-License-Identifier: GPL-2.0-only
//! Optional dm-default-key control for the QEMU initramfs ONLY.
//! The only possible backing store is a newly created regular file on ramfs.
//! There is no device argument, key input, key output or Android command path.
use crate::{lab::loop_device, sys::*};
use std::{
    fs::{self, File, OpenOptions},
    io::{Error, Read, Result, Seek, SeekFrom, Write},
    os::unix::{
        fs::{FileTypeExt, MetadataExt},
        io::AsRawFd,
    },
};
const IMAGE: &str = "/lab/volume.img";
const MARK: &str = "/lab/use-dm";
const BLOCK: &str = "/dev/dm-0";
const NAME: &str = "canopy-synthetic";
const TOTAL: u64 = 256 << 20;
const CREATE: libc::c_ulong = 0xc138fd03;
const REMOVE: libc::c_ulong = 0xc138fd04;
const LOAD: libc::c_ulong = 0xc138fd09;
const RESUME: libc::c_ulong = 0xc138fd06;
const SECURE: u32 = 1 << 15;
const HEADER: usize = 312;
const SPEC: usize = 40;
struct Buffer([u8; 4096]);
impl Buffer {
    fn new() -> Self {
        let mut b = [0u8; 4096];
        put32(&mut b, 0, 4); // dm_ioctl version 4.0.0
        put32(&mut b, 12, 4096);
        put32(&mut b, 16, HEADER as u32);
        b[48..48 + NAME.len()].copy_from_slice(NAME.as_bytes());
        Self(b)
    }
    fn call(&mut self, fd: &File, request: libc::c_ulong) -> Result<()> {
        // All requests below use the stable Linux dm_ioctl header. Only LOAD
        // supplies an extra dm_target_spec, selected from constants below.
        let rc = unsafe { libc::ioctl(fd.as_raw_fd(), request as _, self.0.as_mut_ptr()) };
        if rc < 0 {
            return Err(Error::last_os_error());
        }
        Ok(())
    }
}
fn clear(data: &mut [u8]) {
    for b in data {
        unsafe { std::ptr::write_volatile(b, 0) }
    }
}
impl Drop for Buffer {
    fn drop(&mut self) {
        clear(&mut self.0)
    }
}
struct Mapping {
    control: File,
    key: [u8; 64],
    active: bool,
}
impl Mapping {
    fn new() -> Result<Self> {
        let control = OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/mapper/control")
            .ctx("open DM control")?;
        let mut m = Self {
            control,
            key: [0; 64],
            active: false,
        };
        File::open("/dev/urandom")?.read_exact(&mut m.key)?;
        Ok(m)
    }
    fn attach(&mut self, source: &str) -> Result<()> {
        if !source.starts_with("/dev/loop") || !source[9..].bytes().all(|b| b.is_ascii_digit()) {
            return err(libc::EPERM);
        }
        let mut create = Buffer::new();
        create
            .call(&self.control, CREATE)
            .ctx("create private mapping")?;
        self.active = true;
        let expected = u64at(&create.0, 40);
        let mut table = Buffer::new();
        put32(&mut table.0, 20, 1);
        put32(&mut table.0, 28, SECURE);
        put64(&mut table.0, HEADER + 8, TOTAL / 512);
        table.0[HEADER + 24..HEADER + 35].copy_from_slice(b"default-key");
        const HEX: &[u8] = b"0123456789abcdef";
        let params = &mut table.0[HEADER + SPEC..];
        let mut args = &mut *params;
        args.write_all(b"aes-xts-plain64 ")?;
        for byte in &self.key {
            args.write_all(&[HEX[(byte >> 4) as usize], HEX[(byte & 15) as usize]])?;
        }
        write!(args, " 0 {source} 0 2 sector_size:4096 iv_large_sectors")?;
        let used = 4096 - HEADER - args.len() + 1;
        put32(&mut table.0, HEADER + 20, used.next_multiple_of(8) as u32);
        table
            .call(&self.control, LOAD)
            .ctx("load guest default-key")?;
        drop(table);
        let mut activate = Buffer::new();
        activate
            .call(&self.control, RESUME)
            .ctx("activate guest mapping")?;
        if u32at(&activate.0, 28) & 32 == 0 {
            return Err(bad("DM table not active"));
        }
        let meta = fs::symlink_metadata(BLOCK)?;
        if !meta.file_type().is_block_device()
            || meta.rdev() != expected
            || fs::read_to_string("/sys/block/dm-0/dm/name")?.trim() != NAME
        {
            return Err(bad("unexpected guest device identity"));
        }
        Ok(())
    }
    fn detach(&mut self) -> Result<()> {
        if self.active {
            Buffer::new()
                .call(&self.control, REMOVE)
                .ctx("remove private mapping")?;
            self.active = false;
        }
        Ok(())
    }
}
impl Drop for Mapping {
    fn drop(&mut self) {
        let _ = self.detach();
        clear(&mut self.key)
    }
}

pub struct Disk {
    mapping: Option<Mapping>,
    backing: File,
    _hold: File,
    loop_name: String,
}
impl Disk {
    pub fn new() -> Result<Self> {
        if std::process::id() != 1 || !std::path::Path::new("/canopy-guest").is_file() {
            return err(libc::EPERM);
        }
        let mut seed = OpenOptions::new().read(true).write(true).open(IMAGE)?;
        if !seed.metadata()?.is_file() || seed.metadata()?.len() != TOTAL {
            return Err(invalid("seed size"));
        }
        if !std::path::Path::new(MARK).is_file() {
            let (hold, path) = loop_device(&seed)?;
            return Ok(Self {
                mapping: None,
                backing: seed,
                _hold: hold,
                loop_name: path,
            });
        }
        let backing = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open("/lab/blank.ram")?;
        backing.set_len(TOTAL)?;
        let (hold, path) = loop_device(&backing)?;
        let mut mapping = Mapping::new()?;
        mapping.attach(&path)?;
        println!("CANOPY_DM fresh mapped storage active");
        // Copy allocated groups of the freshly formatted, empty Btrfs seed
        // through the mapped device. Untouched free space contains no files.
        {
            let mut out = OpenOptions::new().write(true).open(BLOCK)?;
            let mut block = [0u8; 65536];
            for i in 0..TOTAL / 65536 {
                seed.read_exact(&mut block)?;
                if block.iter().any(|x| *x != 0) {
                    out.seek(SeekFrom::Start(i * 65536))?;
                    out.write_all(&block)?;
                }
            }
            out.sync_all()?;
        }
        Ok(Self {
            mapping: Some(mapping),
            backing,
            _hold: hold,
            loop_name: path,
        })
    }
    pub fn path(&self) -> String {
        if self.mapping.is_some() {
            BLOCK.to_string()
        } else {
            self.loop_name.clone()
        }
    }
    pub fn cycle(&mut self) -> Result<()> {
        if let Some(m) = self.mapping.as_mut() {
            m.detach()?;
            self.backing.sync_all()?;
            m.attach(&self.loop_name)?;
            println!("CANOPY_DM reloaded isolated mapping");
        }
        Ok(())
    }
    pub fn finish(mut self) -> Result<bool> {
        if let Some(m) = self.mapping.as_mut() {
            m.detach()?;
        }
        self.backing.sync_all()?;
        Ok(self.mapping.is_some())
    }
}
