// SPDX-License-Identifier: GPL-2.0-only
//! Narrow, descriptor-relative file interface. The exact same high-level code
//! runs against Linux or an unprivileged, process-local LKL instance.
//! File descriptors in the two namespaces MUST NEVER be interchanged.
use std::{
    ffi::CString,
    io::{self, Error, ErrorKind, Read, Result, Write},
};

#[cfg(not(all(target_pointer_width = "64", target_endian = "little")))]
compile_error!("Canopy requires a 64-bit little-endian target");
#[cfg(all(feature = "lkl", not(target_arch = "aarch64")))]
compile_error!("The LKL adapter uses arm64 Linux syscall numbers");

pub fn err<T>(code: i32) -> Result<T> {
    Err(Error::from_raw_os_error(code))
}
pub fn invalid(why: &'static str) -> Error {
    Error::new(ErrorKind::InvalidInput, why)
}
pub fn bad(why: &'static str) -> Error {
    Error::new(ErrorKind::InvalidData, why)
}
pub trait Context<T> {
    fn ctx(self, stage: &str) -> Result<T>;
}
impl<T> Context<T> for Result<T> {
    fn ctx(self, stage: &str) -> Result<T> {
        self.map_err(|e| Error::new(e.kind(), format!("{stage}: {e}")))
    }
}

#[cfg(feature = "lkl")]
unsafe extern "C" {
    fn lkl_syscall(nr: i64, args: *mut i64) -> i64;
}

// SAFETY contract for callers: any pointer must live until the synchronous
// syscall returns. Only the fixed wrappers in this module construct arguments.
unsafe fn invoke(nr: i64, args: [i64; 6]) -> Result<usize> {
    #[cfg(feature = "lkl")]
    {
        let mut args = args;
        let r = unsafe { lkl_syscall(nr, args.as_mut_ptr()) };
        if r < 0 {
            return err(-r as i32);
        }
        Ok(r as usize)
    }
    #[cfg(not(feature = "lkl"))]
    {
        let [a, b, c, d, e, f] = args;
        let r = unsafe { libc::syscall(nr, a, b, c, d, e, f) };
        if r < 0 {
            return Err(Error::last_os_error());
        }
        Ok(r as usize)
    }
}
macro_rules! call {
    ($nr:ident,$a:expr,$b:expr,$c:expr,$d:expr,$e:expr,$f:expr) => {{
        let args=[$a as i64,$b as i64,$c as i64,$d as i64,$e as i64,$f as i64];
        // Each wrapper supplies Linux UAPI-sized objects and keeps their
        // owners in scope. LKL never retains any of these syscall arguments.
        unsafe{invoke(libc::$nr as i64,args)}
    }};
}

pub fn u32at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(b[i..i + 4].try_into().unwrap())
}
pub fn u64at(b: &[u8], i: usize) -> u64 {
    u64::from_le_bytes(b[i..i + 8].try_into().unwrap())
}
pub fn put64(b: &mut [u8], i: usize, n: u64) {
    b[i..i + 8].copy_from_slice(&n.to_le_bytes());
}
pub fn put32(b: &mut [u8], i: usize, n: u32) {
    b[i..i + 4].copy_from_slice(&n.to_le_bytes());
}

pub fn component(s: &str) -> Result<CString> {
    if s.is_empty() || s.len() > 255 || matches!(s, "." | "..") || s.contains('/') {
        return Err(invalid("expected a single path component"));
    }
    CString::new(s).map_err(|_| invalid("NUL in name"))
}
#[derive(Debug)]
pub struct Fd(i32);
pub struct Metadata {
    pub mode: u16,
    pub uid: u32,
    pub ino: u64,
    pub size: u64,
    pub modified: i64,
    pub modified_nanos: u32,
}
impl Metadata {
    pub fn regular(&self) -> bool {
        self.mode & 0o170000 == 0o100000
    }
    pub fn dir(&self) -> bool {
        self.mode & 0o170000 == 0o040000
    }
}
#[derive(Copy, Clone, Debug)]
pub struct Space {
    pub total: u64,
    pub available: u64,
}
impl Drop for Fd {
    fn drop(&mut self) {
        let _ = call!(SYS_close, self.0, 0, 0, 0, 0, 0);
    }
}
impl Fd {
    pub fn number(&self) -> i32 {
        self.0
    }
    fn openat(dir: i32, s: &std::ffi::CStr, flags: i32) -> Result<Self> {
        let flags = flags | libc::O_CLOEXEC | libc::O_NOFOLLOW;
        // Linux arm64 overrides O_DIRECTORY and O_NOFOLLOW. LKL uses asm-generic.
        #[cfg(feature = "lkl")]
        let flags = (flags & !(libc::O_NOFOLLOW | libc::O_DIRECTORY))
            | 0o400000
            | if flags & libc::O_DIRECTORY != 0 {
                0o200000
            } else {
                0
            };
        call!(SYS_openat, dir, s.as_ptr(), flags, 0o600, 0, 0).map(|n| Self(n as i32))
    }
    // The pipe must be created inside the same kernel that owns the
    // snapshot FD. Never pass an Android/host fd to a guest ioctl.
    pub fn pipe() -> Result<(Self, Self)> {
        let mut pair = [-1i32; 2];
        call!(SYS_pipe2, pair.as_mut_ptr(), libc::O_CLOEXEC, 0, 0, 0, 0)?;
        Ok((Self(pair[0]), Self(pair[1])))
    }
    pub fn root(path: &str) -> Result<Self> {
        let s = CString::new(path).map_err(|_| invalid("bad mount point"))?;
        Self::openat(libc::AT_FDCWD, &s, libc::O_RDONLY | libc::O_DIRECTORY)
    }
    #[cfg(feature = "local-recovery")]
    pub fn reopen(&self) -> Result<Self> {
        Self::openat(self.0, c".", libc::O_RDONLY | libc::O_DIRECTORY)
    }
    pub fn dir(&self, name: &str) -> Result<Self> {
        Self::openat(
            self.0,
            &component(name)?,
            libc::O_RDONLY | libc::O_DIRECTORY,
        )
    }
    pub fn reader(&self, name: &str) -> Result<Self> {
        let f = Self::openat(self.0, &component(name)?, libc::O_RDONLY | libc::O_NONBLOCK)?;
        if !f.stat()?.regular() {
            return err(libc::EINVAL);
        }
        Ok(f)
    }
    pub fn create(&self, name: &str) -> Result<Self> {
        Self::openat(
            self.0,
            &component(name)?,
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
        )
    }
    pub fn mkdir(&self, name: &str) -> Result<()> {
        let s = component(name)?;
        call!(SYS_mkdirat, self.0, s.as_ptr(), 0o700, 0, 0, 0).map(drop)
    }
    pub fn unlink(&self, name: &str) -> Result<()> {
        let s = component(name)?;
        call!(SYS_unlinkat, self.0, s.as_ptr(), 0, 0, 0, 0).map(drop)
    }
    pub fn rename(&self, before: &str, after: &str, flags: u32) -> Result<()> {
        let a = component(before)?;
        let b = component(after)?;
        call!(
            SYS_renameat2,
            self.0,
            a.as_ptr(),
            self.0,
            b.as_ptr(),
            flags,
            0
        )
        .map(drop)
    }
    pub fn reflink_from(&self, source: &Fd) -> Result<()> {
        // FICLONE takes a descriptor value, unlike pointer-based Btrfs ioctls.
        call!(SYS_ioctl, self.0, 0x40049409u32, source.0, 0, 0, 0).map(drop)
    }
    pub fn sync_fs(&self) -> Result<()> {
        call!(SYS_syncfs, self.0, 0, 0, 0, 0, 0).map(drop)
    }
    pub fn set_modified(&self, from: &Metadata) -> Result<()> {
        // Linux futimens uses utimensat(fd, NULL, times, 0).
        // Two 64-bit timespec values. Leave the access timestamp alone.
        let times = [
            0i64,
            libc::UTIME_OMIT,
            from.modified,
            i64::from(from.modified_nanos),
        ];
        call!(SYS_utimensat, self.0, 0, times.as_ptr(), 0, 0, 0).map(drop)
    }
    pub fn sync_file(&self) -> Result<()> {
        call!(SYS_fsync, self.0, 0, 0, 0, 0, 0).map(drop)
    }
    pub fn stat(&self) -> Result<Metadata> {
        // UAPI statx is a fixed 256-byte structure across libc implementations.
        let mut st = [0u64; 32];
        call!(
            SYS_statx,
            self.0,
            c"".as_ptr(),
            libc::AT_EMPTY_PATH,
            0x7ff,
            st.as_mut_ptr(),
            0
        )?;
        if st[0] & 0x30b != 0x30b {
            return Err(bad("incomplete statx"));
        }
        Ok(Metadata {
            mode: (st[3] >> 32) as u16,
            uid: (st[2] >> 32) as u32,
            ino: st[4],
            size: st[5],
            modified: st[14] as i64,
            modified_nanos: st[15] as u32,
        })
    }
    pub fn space(&self) -> Result<Space> {
        let mut s = [0u64; 16];
        // asm-generic syscall 44 is missing from libc's Android arm64 constants.
        #[cfg(target_arch = "aarch64")]
        unsafe {
            invoke(44, [self.0 as i64, s.as_mut_ptr() as i64, 0, 0, 0, 0])?;
        }
        #[cfg(not(target_arch = "aarch64"))]
        call!(SYS_fstatfs, self.0, s.as_mut_ptr(), 0, 0, 0, 0)?;
        if s[0] as u32 != 0x9123683e {
            return err(libc::ENODEV);
        }
        Ok(Space {
            total: s[1].saturating_mul(s[2]),
            available: s[1].saturating_mul(s[4]),
        })
    }
    /// SAFETY: request must match the buffer layout, including variable-length
    /// output. No ioctl that embeds a userspace pointer is accepted by this app.
    pub unsafe fn ioctl(&self, req: u32, buffer: &mut [u8]) -> Result<()> {
        if buffer.len() < ((req >> 16) & 0x3fff) as usize {
            return err(libc::EINVAL);
        }
        call!(SYS_ioctl, self.0, req, buffer.as_mut_ptr(), 0, 0, 0).map(drop)
    }
    pub fn read_property(&self) -> Result<Option<String>> {
        let mut buf = [0u8; 32];
        match call!(
            SYS_fgetxattr,
            self.0,
            c"btrfs.compression".as_ptr(),
            buf.as_mut_ptr(),
            buf.len(),
            0,
            0
        ) {
            Ok(0) => Ok(None),
            Ok(n) => String::from_utf8(buf[..n].to_vec())
                .map(Some)
                .map_err(|_| bad("bad compression property")),
            Err(e) if e.raw_os_error() == Some(libc::ENODATA) => Ok(None),
            Err(e) => Err(e),
        }
    }
    pub fn property(&self, value: Option<&str>) -> Result<()> {
        let key = c"btrfs.compression";
        if let Some(p) = value {
            call!(
                SYS_fsetxattr,
                self.0,
                key.as_ptr(),
                p.as_ptr(),
                p.len(),
                0,
                0
            )?;
        } else if let Err(e) = call!(SYS_fremovexattr, self.0, key.as_ptr(), 0, 0, 0, 0)
            && e.raw_os_error() != Some(libc::ENODATA)
        {
            return Err(e);
        }
        if self.read_property()?.as_deref() != value {
            return Err(bad("property read-back mismatch"));
        }
        Ok(())
    }
    pub fn names(&self, limit: usize) -> Result<Vec<String>> {
        let stream = Self::openat(self.0, c".", libc::O_RDONLY | libc::O_DIRECTORY)?;
        let mut buf = [0u8; 8192];
        let mut names = Vec::new();
        loop {
            let n = match call!(
                SYS_getdents64,
                stream.0,
                buf.as_mut_ptr(),
                buf.len(),
                0,
                0,
                0
            ) {
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                other => other?,
            };
            if n == 0 {
                return Ok(names);
            }
            let mut left = &buf[..n];
            while !left.is_empty() {
                if left.len() < 20 {
                    return Err(bad("truncated dirent"));
                }
                let size = u16::from_le_bytes([left[16], left[17]]) as usize;
                if size < 20 || size > left.len() || !size.is_multiple_of(8) {
                    return Err(bad("invalid dirent"));
                }
                let raw = &left[19..size];
                let end = raw
                    .iter()
                    .position(|x| *x == 0)
                    .ok_or_else(|| bad("missing NUL"))?;
                let text = std::str::from_utf8(&raw[..end]).map_err(|_| bad("invalid name"))?;
                if !matches!(text, "." | "..") {
                    if names.len() >= limit {
                        return err(libc::EOVERFLOW);
                    }
                    names.push(text.to_owned());
                }
                left = &left[size..];
            }
        }
    }
}
impl Read for Fd {
    fn read(&mut self, b: &mut [u8]) -> Result<usize> {
        call!(SYS_read, self.0, b.as_mut_ptr(), b.len(), 0, 0, 0)
    }
}
impl Write for Fd {
    fn write(&mut self, b: &[u8]) -> Result<usize> {
        call!(SYS_write, self.0, b.as_ptr(), b.len(), 0, 0, 0)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_paths() {
        for s in ["", ".", "..", "x/y", "a\0b", &"a".repeat(256)] {
            assert!(component(s).is_err())
        }
    }
    #[test]
    fn accept_component() {
        assert!(component("测试").is_ok())
    }
    #[cfg(not(feature = "lkl"))]
    #[test]
    fn metadata_matches_linux() {
        use std::os::unix::fs::MetadataExt;
        let f = Fd::root(".").unwrap().stat().unwrap();
        let raw = std::fs::metadata(".").unwrap();
        assert!(f.dir());
        assert_eq!(f.uid, raw.uid());
        assert_eq!(f.ino, raw.ino());
        assert_eq!(f.modified, raw.mtime());
        assert_eq!(f.size, raw.size());
    }
}
