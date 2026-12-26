// SPDX-License-Identifier: GPL-2.0-only
//! A test-only volatile write cache for precisely one new local userdata file.
//! One QEMU client, a private Unix socket and the fixed newstyle NBD subset
//! documented at https://github.com/NetworkBlockDevice/nbd/blob/master/doc/proto.md
//! No TCP listener, no kernel nbd device and no arbitrary backing path.
use super::*;
use std::{
    collections::BTreeMap,
    os::unix::{
        fs::{FileExt, MetadataExt, OpenOptionsExt},
        net::UnixListener,
    },
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
        mpsc::{self, Receiver},
    },
    thread::{self, JoinHandle},
};

const SECTOR: usize = 512;
const LIMIT: usize = 32 << 20;
const RUNNING: u8 = 0;
const ARMED: u8 = 1;
const RELEASE: u8 = 2;
const SOCKET: &str = "userdata-cache.sock";
const OPTION_MAGIC: u64 = 0x49484156454f5054;
const REPLY_MAGIC: u64 = 0x0003e889045565a9;
const FLAGS: u16 = 1 | 4 | 8; // HAS_FLAGS, SEND_FLUSH, SEND_FUA
const MAX_DIRTY: usize = (256 << 20) / SECTOR;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Failure {
    Lost,
    Partial,
}
impl Failure {
    fn label(self) -> &'static str {
        match self {
            Self::Lost => "lose_unflushed",
            Self::Partial => "persist_alternate_pages",
        }
    }
}

struct Disk {
    file: fs::File,
    size: u64,
    dirty: BTreeMap<u64, Box<[u8; SECTOR]>>,
    writes: u64,
    flushes: u64,
    fua: u64,
}
impl Disk {
    fn new(file: fs::File) -> Result<Self> {
        let size = file.metadata()?.len();
        Ok(Self {
            file,
            size,
            dirty: BTreeMap::new(),
            writes: 0,
            flushes: 0,
            fua: 0,
        })
    }
    fn check(&self, offset: u64, len: usize) -> Result<()> {
        require(
            len > 0
                && len <= LIMIT
                && len.is_multiple_of(SECTOR)
                && offset.is_multiple_of(SECTOR as u64)
                && offset
                    .checked_add(len as u64)
                    .is_some_and(|end| end <= self.size),
            "invalid virtual disk range",
        )
    }
    fn read(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
        self.check(offset, buf.len())?;
        self.file.read_exact_at(buf, offset)?;
        for (&addr, block) in self.dirty.range(offset..offset + buf.len() as u64) {
            let idx = (addr - offset) as usize;
            buf[idx..idx + SECTOR].copy_from_slice(&block[..]);
        }
        Ok(())
    }
    fn write(&mut self, offset: u64, buf: &[u8], fua: bool) -> Result<()> {
        self.check(offset, buf.len())?;
        if fua {
            self.file.write_all_at(buf, offset)?;
            self.file.sync_data()?;
            self.fua += 1;
        }
        for (n, block) in buf.as_chunks::<SECTOR>().0.iter().enumerate() {
            let address = offset + (n * SECTOR) as u64;
            if fua {
                self.dirty.remove(&address);
            } else {
                let entry = self
                    .dirty
                    .entry(address)
                    .or_insert_with(|| Box::new([0; SECTOR]));
                entry.copy_from_slice(block);
                require(
                    self.dirty.len() <= MAX_DIRTY,
                    "volatile test cache limit reached",
                )?;
            }
        }
        self.writes += 1;
        Ok(())
    }
    fn flush(&mut self) -> Result<()> {
        let mut data = Vec::new();
        let mut start = 0;
        for (offset, block) in std::mem::take(&mut self.dirty) {
            if !data.is_empty() && (start + data.len() as u64 != offset || data.len() >= 1 << 20) {
                self.file.write_all_at(&data, start)?;
                data.clear();
            }
            if data.is_empty() {
                start = offset;
            }
            data.extend_from_slice(&block[..]);
        }
        if !data.is_empty() {
            self.file.write_all_at(&data, start)?;
        }
        self.file.sync_data()?;
        self.flushes += 1;
        Ok(())
    }
    fn fail(&mut self, mode: Failure) -> Result<Value> {
        // Keep either none or alternating *distinct* 4 KiB regions, ordered
        // by block address. Count only bytes in sectors which really changed.
        let mut prev = None;
        let mut pages = 0;
        let mut lost = 0u64;
        let mut persisted = 0u64;
        let mut matches = 0u64;
        let mut existing = [0; SECTOR];
        let pending = self.dirty.len() * SECTOR;
        for (offset, block) in std::mem::take(&mut self.dirty) {
            self.file.read_exact_at(&mut existing, offset)?;
            if existing == *block {
                matches += SECTOR as u64;
                continue;
            }
            let page = offset / 4096;
            if prev != Some(page) {
                prev = Some(page);
                pages += 1;
            }
            if mode == Failure::Partial && pages % 2 == 0 {
                self.file.write_all_at(&block[..], offset)?;
                persisted += SECTOR as u64;
            } else {
                lost += SECTOR as u64;
            }
        }
        self.file.sync_data()?;
        require(
            lost > 0 && (mode == Failure::Lost || persisted > 0),
            "no observable cache loss",
        )?;
        Ok(
            json!({"model":mode.label(),"pending_bytes":pending,"changed_pages":pages,
            "lost_sector_bytes":lost,"destaged_sector_bytes":persisted,"unchanged_sector_bytes":matches,
            "write_requests":self.writes,"flushes_completed":self.flushes,"fua_completed":self.fua,
            "flush_acknowledged_at_cut":false,"block_size":SECTOR,"target":"userdata"}),
        )
    }
}

fn take<const N: usize>(socket: &mut UnixStream) -> Result<[u8; N]> {
    let mut b = [0; N];
    socket.read_exact(&mut b)?;
    Ok(b)
}
fn reply(s: &mut UnixStream, option: u32, kind: u32, data: &[u8]) -> Result<()> {
    s.write_all(&REPLY_MAGIC.to_be_bytes())?;
    for value in [option, kind, data.len() as u32] {
        s.write_all(&value.to_be_bytes())?;
    }
    s.write_all(data)
}
fn handshake(s: &mut UnixStream, size: u64) -> Result<()> {
    s.write_all(b"NBDMAGICIHAVEOPT")?;
    s.write_all(&3u16.to_be_bytes())?;
    let flags = u32::from_be_bytes(take(s)?);
    require(flags & 1 == 1 && flags & !3 == 0, "unexpected NBD client")?;
    let mut info = Vec::from(0u16.to_be_bytes());
    info.extend(size.to_be_bytes());
    info.extend(FLAGS.to_be_bytes());
    for _ in 0..16 {
        require(
            u64::from_be_bytes(take(s)?) == OPTION_MAGIC,
            "bad NBD option",
        )?;
        let option = u32::from_be_bytes(take(s)?);
        let len = u32::from_be_bytes(take(s)?) as usize;
        require(len <= 4096, "oversized NBD option")?;
        let mut body = vec![0; len];
        s.read_exact(&mut body)?;
        match option {
            1 if len == 0 => {
                s.write_all(&info[2..])?;
                if flags & 2 == 0 {
                    s.write_all(&[0; 124])?;
                }
                return Ok(());
            }
            6 | 7 => {
                require(
                    len >= 6 && body[..4] == [0; 4],
                    "expected unnamed lab export",
                )?;
                let count = u16::from_be_bytes([body[4], body[5]]) as usize;
                require(len == 6 + 2 * count, "unexpected NBD info size")?;
                reply(s, option, 3, &info)?;
                if body[6..].as_chunks::<2>().0.contains(&[0, 3]) {
                    let mut sizes = Vec::from(3u16.to_be_bytes());
                    for n in [SECTOR as u32, 4096, LIMIT as u32] {
                        sizes.extend(n.to_be_bytes());
                    }
                    reply(s, option, 3, &sizes)?;
                }
                reply(s, option, 1, &[])?;
                if option == 7 {
                    return Ok(());
                }
            }
            2 => return Err(io::Error::other("NBD client aborted")),
            _ => reply(s, option, 0x80000001, &[])?,
        }
    }
    Err(io::Error::other("too many NBD negotiation options"))
}

fn serve(
    listener: UnixListener,
    mut disk: Disk,
    mode: Failure,
    signal: &AtomicU8,
    tx: &mpsc::Sender<Result<Value>>,
) -> Result<()> {
    let start = Instant::now();
    let mut socket = loop {
        match listener.accept() {
            Ok((s, _)) => break s,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                require(
                    start.elapsed() < Duration::from_secs(20)
                        && signal.load(Ordering::Acquire) != RELEASE,
                    "no QEMU connection",
                )?;
                sleep(Duration::from_millis(5));
            }
            Err(e) => return Err(e),
        }
    };
    drop(listener);
    socket.set_read_timeout(Some(Duration::from_secs(90)))?;
    socket.set_write_timeout(Some(Duration::from_secs(30)))?;
    handshake(&mut socket, disk.size)?;
    let mut buf = Vec::<u8>::new();
    loop {
        let head = take::<28>(&mut socket)?;
        require(
            head[..4] == 0x25609513u32.to_be_bytes(),
            "bad NBD request header",
        )?;
        let flags = u16::from_be_bytes([head[4], head[5]]);
        let op = u16::from_be_bytes([head[6], head[7]]);
        let offset = u64::from_be_bytes(head[16..24].try_into().unwrap());
        let length = u32::from_be_bytes(head[24..].try_into().unwrap()) as usize;
        require(
            length <= LIMIT && (flags == 0 || (op == 1 && flags == 1)),
            "unexpected NBD request",
        )?;
        buf.resize(length, 0);
        match op {
            0 => disk.read(offset, &mut buf)?,
            1 => {
                socket.read_exact(&mut buf)?;
                disk.write(offset, &buf, flags & 1 != 0)?;
            }
            2 => return Err(io::Error::other("guest disconnected before cut")),
            3 if offset == 0 && length == 0 => {
                if signal.load(Ordering::Acquire) == ARMED && disk.dirty.len() >= 32 {
                    let record = disk.fail(mode)?;
                    tx.send(Ok(record))
                        .map_err(|_| io::Error::other("test stopped"))?;
                    // Do not acknowledge the intercepted FLUSH or accept more
                    // requests. Keep the connection up until QEMU has stopped.
                    while signal.load(Ordering::Acquire) != RELEASE {
                        sleep(Duration::from_millis(10));
                    }
                    return Ok(());
                }
                disk.flush()?;
            }
            _ => return Err(io::Error::other(format!("unexpected NBD operation {op}"))),
        }
        socket.write_all(&0x67446698u32.to_be_bytes())?;
        socket.write_all(&[0; 4])?;
        socket.write_all(&head[8..16])?;
        if op == 0 {
            socket.write_all(&buf)?;
        }
    }
}

pub struct Cache {
    state: Arc<AtomicU8>,
    result: Receiver<Result<Value>>,
    worker: Option<JoinHandle<()>>,
}
impl Cache {
    pub fn start(stage: &str, image: &str) -> Result<Option<Self>> {
        if wal::round(stage).is_none() || !Path::new("cache.enabled").is_file() {
            return Ok(None);
        }
        require(
            image == "active/userdata.raw"
                && wal::interrupt_test()
                && !Path::new("treelog-control.enabled").exists(),
            "wrong cache experiment",
        )?;
        let mode = match fs::read_to_string("cache.enabled")?.as_str() {
            "alternate" if wal::cycling() => {
                if wal::round(stage).unwrap().is_multiple_of(2) {
                    Failure::Partial
                } else {
                    Failure::Lost
                }
            }
            "all" => Failure::Lost,
            "partial" => Failure::Partial,
            _ => return Err(io::Error::other("unknown cache model")),
        };
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(image)?;
        let meta = file.metadata()?;
        require(
            meta.is_file() && meta.nlink() == 1 && meta.len() == 2 << 30,
            "expected disposable 2 GiB userdata",
        )?;
        file.try_lock()
            .map_err(|_| io::Error::other("virtual disk busy"))?;
        let disk = Disk::new(file)?;
        let listener = UnixListener::bind(SOCKET)?;
        listener.set_nonblocking(true)?;
        let state = Arc::new(AtomicU8::new(RUNNING));
        let (tx, result) = mpsc::channel();
        let signal = Arc::clone(&state);
        let worker = thread::spawn(move || {
            if let Err(e) = serve(listener, disk, mode, &signal, &tx) {
                let _ = tx.send(Err(e));
            }
        });
        Ok(Some(Self {
            state,
            result,
            worker: Some(worker),
        }))
    }
    pub fn configure(&self, cmd: &mut Command) {
        cmd.args(["-blockdev",&format!("driver=nbd,node-name=d2,server.type=unix,server.path={SOCKET}"),
          "-device","virtio-blk-device,drive=d2,bus=virtio-mmio-bus.31,write-cache=on,discard=off,write-zeroes=off"]);
    }
    pub fn trigger(&self, guest: &mut UnixStream) -> Result<Value> {
        self.state.store(ARMED, Ordering::Release);
        // Request fsync on a separate synthetic file. The first non-trivial
        // FLUSH after arming may also belong to a concurrent Android task.
        guest.write_all(b"\ndd if=/dev/zero of=/data/local/tmp/canopy-pressure bs=65536 count=128 conv=fsync </dev/null >/dev/null 2>&1\n")?;
        self.result
            .recv_timeout(Duration::from_secs(25))
            .map_err(|_| io::Error::other("no populated flush to interrupt"))?
    }
    pub fn check(&self) -> Result<()> {
        if let Ok(result) = self.result.try_recv() {
            result?;
            return Err(io::Error::other("unexpected premature cut"));
        }
        Ok(())
    }
}
impl Drop for Cache {
    fn drop(&mut self) {
        self.state.store(RELEASE, Ordering::Release);
        if let Some(thread) = self.worker.take() {
            let _ = thread.join();
        }
        let _ = fs::remove_file(SOCKET);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch() -> Disk {
        let f = run("mktemp", &[]).unwrap();
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&f)
            .unwrap();
        fs::remove_file(&f).unwrap();
        file.set_len(64 << 10).unwrap();
        Disk::new(file).unwrap()
    }

    #[test]
    fn cache_reads_latest_updates_and_drops_unflushed_sectors() {
        let mut disk = scratch();
        disk.write(0, &[1; SECTOR * 3], false).unwrap();
        disk.flush().unwrap();
        disk.write(SECTOR as u64, &[2; SECTOR * 2], false).unwrap();
        disk.write(2 * SECTOR as u64, &[3; SECTOR], true).unwrap();
        let mut read = [0; SECTOR * 3];
        disk.read(0, &mut read).unwrap();
        assert_eq!(
            read.as_chunks::<SECTOR>().0,
            &[[1; SECTOR], [2; SECTOR], [3; SECTOR]]
        );
        let result = disk.fail(Failure::Lost).unwrap();
        assert_eq!(result["lost_sector_bytes"], SECTOR);
        assert_eq!(result["fua_completed"], 1);
        disk.read(0, &mut read).unwrap();
        assert_eq!(
            read.as_chunks::<SECTOR>().0,
            &[[1; SECTOR], [1; SECTOR], [3; SECTOR]]
        );
    }

    #[test]
    fn partial_cut_does_not_mix_sectors_within_a_changed_page() {
        let mut disk = scratch();
        disk.write(0, &[4; 16384], false).unwrap();
        disk.write(0, &[5; 8192], false).unwrap();
        let record = disk.fail(Failure::Partial).unwrap();
        assert_eq!(record["changed_pages"], 4);
        assert_eq!(record["pending_bytes"], 16384);
        assert_eq!(record["lost_sector_bytes"], 8192);
        assert_eq!(record["destaged_sector_bytes"], 8192);
        let mut read = [0; 16384];
        disk.read(0, &mut read).unwrap();
        assert_eq!(
            read.as_chunks::<4096>().0,
            &[[0; 4096], [5; 4096], [0; 4096], [4; 4096]]
        );
    }

    #[test]
    fn refuse_invalid_or_unobservable_faults() {
        let mut disk = scratch();
        assert!(disk.write(1, &[1; 512], false).is_err());
        assert!(disk.write(0, &[], false).is_err());
        assert!(disk.write(65536, &[1; 512], false).is_err());
        assert!(disk.read(u64::MAX - 511, &mut [0; 1024]).is_err());
        disk.write(0, &[0; 16384], false).unwrap();
        assert!(disk.fail(Failure::Lost).is_err());
    }
}
