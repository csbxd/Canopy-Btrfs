// SPDX-License-Identifier: GPL-2.0-only
//! Snapshot identity is both the managed name and the subvolume UUID, never
//! just a string supplied by the Android activity.
use crate::{btrfs::*, sys::*};
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{ErrorKind, Read, Result},
    time::{SystemTime, UNIX_EPOCH},
};

pub const SNAP_LIMIT: usize = 128;
pub const FILE_LIMIT: usize = 256;
const RESERVE: u64 = 24 << 20;
pub const MAX_FILE: u64 = 96 << 20;
pub const ACTIVE: &str = "current";
const PENDING: &str = "@switch";
const TEMP: &str = ".importing";
pub fn hex(data: &[u8]) -> String {
    const DIG: &[u8] = b"0123456789abcdef";
    data.iter()
        .flat_map(|&c| {
            [
                DIG[(c >> 4) as usize] as char,
                DIG[(c & 15) as usize] as char,
            ]
        })
        .collect()
}
fn decode(h: &str, max: usize) -> Result<String> {
    if h.len() > 2 * max
        || h.len() % 2 != 0
        || !h
            .bytes()
            .all(|x| x.is_ascii_digit() || (b'a'..=b'f').contains(&x))
    {
        return Err(invalid("invalid encoded name"));
    }
    let b = (0..h.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&h[i..i + 2], 16).unwrap())
        .collect();
    let s = String::from_utf8(b).map_err(|_| invalid("invalid UTF-8"))?;
    if s.chars().any(char::is_control) {
        return Err(invalid("control character in name"));
    }
    Ok(s)
}
fn label(name: &str) -> Result<(u64, String)> {
    let mut fields = name.split('-');
    match (
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
    ) {
        (Some("cp"), Some(t), Some(salt), Some(text), None)
            if (1..=15).contains(&t.len())
                && t.bytes().all(|x| x.is_ascii_digit())
                && salt.len() == 8
                && salt
                    .bytes()
                    .all(|x| x.is_ascii_hexdigit() && !x.is_ascii_uppercase()) =>
        {
            Ok((
                t.parse().map_err(|_| invalid("timestamp"))?,
                decode(text, 64)?,
            ))
        }
        _ => Err(invalid("unmanaged snapshot name")),
    }
}
fn snap_name(label: &str) -> Result<String> {
    if label.len() > 64 || label.chars().any(char::is_control) {
        return Err(invalid("label exceeds 64 bytes or contains controls"));
    }
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let mut salt = [0; 4];
    File::open("/dev/urandom")?.read_exact(&mut salt)?;
    Ok(format!("cp-{ms}-{}-{}", hex(&salt), hex(label.as_bytes())))
}
fn blob(name: &str) -> Result<String> {
    component(name)?;
    if name.len() > 112 || name.chars().any(char::is_control) {
        return Err(invalid("file name exceeds 112 bytes or contains controls"));
    }
    Ok(format!("f-{}", hex(name.as_bytes())))
}
pub fn try_existing(r: Result<()>) -> Result<()> {
    match r {
        Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(()),
        other => other,
    }
}
pub fn layout(top: &Fd) -> Result<()> {
    if top.info()?.id != TOP {
        return Err(invalid("not the Btrfs top level"));
    }
    try_existing(top.mkdir(HISTORY))?;
    match top.dir(DATA) {
        Err(e) if e.kind() == ErrorKind::NotFound => {
            top.make_subvolume(DATA, None, false)?;
            top.dir(DATA)?.property(Some("zstd"))?;
            top.sync_fs()?;
        }
        other => drop(other?),
    }
    Ok(())
}

pub struct Volume {
    pub top: Fd,
    pub history: Fd,
    pub data: Fd,
    // Live mode deliberately has no file browser, overwrite or rollback APIs.
    live: bool,
}
impl Volume {
    pub fn open(top: Fd, active: Option<Fd>, live: bool) -> Result<Self> {
        if top.info()?.id != TOP {
            return err(libc::EXDEV);
        }
        let history = top.dir(HISTORY)?;
        let st = history.stat()?;
        let root = top.dir(DATA)?;
        let id = root.info()?;
        let data = active.unwrap_or(root);
        let current = data.info()?;
        if !st.dir()
            || st.ino == 256
            || st.uid != 0
            || st.mode & 0o077 != 0
            || id.parent != TOP
            || id.name != DATA
            || id.read_only
            || id.id < 256
            || id.id != current.id
            || id.uuid != current.uuid
            || data.fsid()? != top.fsid()?
            || history.fsid()? != top.fsid()?
        {
            return Err(invalid("unsafe Btrfs layout or mount identity mismatch"));
        }
        Ok(Self {
            top,
            history,
            data,
            live,
        })
    }
    fn snapshots(&self) -> Result<Vec<(String, Info)>> {
        let mut v = Vec::new();
        for name in self.history.names(SNAP_LIMIT + 16)? {
            if !name.starts_with("cp-") {
                continue;
            }
            let (_, info) = self.snapshot(&name)?;
            v.push((name, info));
        }
        v.sort_by(|a, b| b.1.id.cmp(&a.1.id));
        Ok(v)
    }
    pub fn snapshot(&self, name: &str) -> Result<(Fd, Info)> {
        label(name)?;
        let child = self.history.dir(name)?;
        let info = child.info()?;
        if !info.read_only
            || info.id < 256
            || info.parent != TOP
            || info.name != name
            || info.origin == [0; 16]
            || child.fsid()? != self.top.fsid()?
        {
            return Err(invalid("not a managed read-only snapshot"));
        }
        Ok((child, info))
    }
    pub fn save(&self, text: &str) -> Result<(String, Info)> {
        if self.snapshots()?.len() >= SNAP_LIMIT {
            return err(libc::EDQUOT);
        }
        self.room(0)?;
        let name = snap_name(text)?;
        let info = self.history.make_subvolume(&name, Some(&self.data), true)?;
        Ok((name, info))
    }
    fn checked(&self, name: &str, expected: &str) -> Result<(Fd, Info)> {
        let pair = self.snapshot(name)?;
        if hex(&pair.1.uuid) != expected {
            return err(libc::ESTALE);
        }
        Ok(pair)
    }
    pub fn delete_snapshot(&self, name: &str, expected: &str) -> Result<()> {
        let (child, info) = self.checked(name, expected)?;
        drop(child);
        self.history.destroy_checked(name, &info, !self.live)
    }
    fn room(&self, needed: u64) -> Result<()> {
        let s = self.data.space()?;
        let reserve = if self.live {
            RESERVE.max(s.total / 20)
        } else {
            RESERVE
        };
        if s.available < needed + reserve {
            return err(libc::ENOSPC);
        }
        Ok(())
    }
    pub fn policy(&self, how: &str) -> Result<()> {
        let property = match how {
            "none" => None,
            "lzo" | "zlib" | "zstd" => Some(how),
            _ => return Err(invalid("invalid compression policy")),
        };
        self.data.property(property)?;
        self.data.sync_fs()
    }
    fn private(&self) -> Result<()> {
        if self.live { err(libc::EPERM) } else { Ok(()) }
    }
    fn files(&self, folder: &Fd) -> Result<Vec<(String, Usage, i64)>> {
        self.private()?;
        let mut rows = Vec::new();
        for name in folder.names(FILE_LIMIT + 32)? {
            let Some(id) = name.strip_prefix("f-") else {
                continue;
            };
            let visible = decode(id, 112)?;
            if blob(&visible)? != name {
                return Err(bad("file name mismatch"));
            }
            let f = folder.reader(&name)?;
            let meta = f.stat()?;
            rows.push((visible, f.measure()?, meta.modified));
        }
        rows.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
        Ok(rows)
    }
    pub fn import(&self, name: &str, mut stream: impl Read, replace: bool) -> Result<()> {
        self.private()?;
        let target = blob(name)?;
        let entries = self.data.names(FILE_LIMIT + 32)?;
        let exists = entries.contains(&target);
        if exists && !replace {
            return err(libc::EEXIST);
        }
        if !exists && entries.iter().filter(|n| n.starts_with("f-")).count() >= FILE_LIMIT {
            return err(libc::EDQUOT);
        }
        self.room(0)?;
        if entries.iter().any(|s| s == TEMP) {
            self.data.unlink(TEMP)?;
        }
        let mut file = self.data.create(TEMP)?;
        let written = (|| {
            use std::io::Write;
            let mut buf = [0u8; 65536];
            let mut total = 0u64;
            loop {
                let n = stream.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                total += n as u64;
                if total > MAX_FILE {
                    return err(libc::EFBIG);
                }
                self.room(n as u64)?;
                file.write_all(&buf[..n])?;
            }
            file.sync_file()?;
            drop(file);
            self.data
                .rename(TEMP, &target, if replace { 0 } else { 1 })?;
            self.data.sync_fs()
        })();
        if written.is_err() {
            let _ = self.data.unlink(TEMP);
        }
        written
    }
    pub fn file(&self, view: &str, name: &str) -> Result<Fd> {
        self.private()?;
        self.view(view)?.reader(&blob(name)?)
    }
    pub fn remove(&self, name: &str) -> Result<()> {
        self.private()?;
        self.data.unlink(&blob(name)?)?;
        self.data.sync_fs()
    }
    fn view(&self, id: &str) -> Result<Fd> {
        if id == ACTIVE {
            self.top.dir(DATA)
        } else {
            Ok(self.snapshot(id)?.0)
        }
    }
    pub fn restore(&self, name: &str, expected: &str) -> Result<String> {
        self.private()?;
        let (src, _) = self.checked(name, expected)?;
        // All private writers hold the exclusive host image lock. A read-only
        // safety snapshot is durable before the atomic exchange. Until then
        // @userdata still names the original subvolume.
        let (backup, _) = self.save("恢复前自动快照")?;
        self.top.make_subvolume(PENDING, Some(&src), false)?;
        self.top.rename(DATA, PENDING, 2)?; // RENAME_EXCHANGE
        self.top.sync_fs()?;
        Ok(backup)
    }
    pub fn cleanup_private(&self) -> Result<()> {
        self.private()?;
        // @switch is always expendable: either an uncommitted clone or the
        // previous subvolume already saved by restore(). No cleanup in live mode.
        match self.top.dir(PENDING) {
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            result => {
                let folder = result?;
                let info = folder.info()?;
                if info.read_only || info.parent != TOP || info.id == self.data.info()?.id {
                    return Err(bad("unexpected pending subvolume"));
                }
                let saved = self.snapshots()?;
                if !saved
                    .iter()
                    .any(|(_, snap)| snap.origin == info.uuid || snap.uuid == info.origin)
                {
                    return Err(bad("refusing to discard an unmatched subvolume"));
                }
                drop(folder);
                self.top.destroy_checked(PENDING, &info, true)?;
            }
        }
        match self.data.unlink(TEMP) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            other => other,
        }
    }
    pub fn status(&self, view: &str) -> Result<Value> {
        let info = self.data.info()?;
        let space = self.data.space()?;
        let mut usage = Usage::default();
        let mut files = Vec::new();
        if !self.live {
            for (name, u, modified) in self.files(&self.view(view)?)? {
                usage.add(&u);
                files.push(
                    json!({"name":name,"bytes":u.logical,"stored":u.stored,"encoded":u.encoded,
                      "methods":u.methods,"modified":modified,"extents":u.extents}),
                );
            }
        } else if view != ACTIVE {
            return err(libc::EPERM);
        }
        let mut snaps = Vec::new();
        for (id, s) in self.snapshots()? {
            let (ms, text) = label(&id)?;
            snaps.push(
                json!({"name":id,"subvol":s.id,"uuid":hex(&s.uuid),"label":text,
                "time":ms,"created":s.created,"readOnly":s.read_only,"generation":s.generation}),
            );
        }
        Ok(
            json!({"engine":if self.live{"userdata"}else if cfg!(feature="lkl"){"lkl"}else{"kernel"},
          "fs":"btrfs","source":info.id,"view":view,"uuid":hex(&info.uuid),"generation":info.generation,
          "policy":self.data.read_property()?.as_deref().unwrap_or("none"),"available":space.available,
          "total":space.total,"bytes":usage.logical,"stored":usage.stored,"encoded":usage.encoded,
          "files":files,"snapshots":snaps}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chinese_names() {
        let id = snap_name("升级前 · 测试").unwrap();
        assert_eq!(label(&id).unwrap().1, "升级前 · 测试");
        assert_eq!(
            decode(&blob("文档.pdf").unwrap()[2..], 112).unwrap(),
            "文档.pdf"
        );
    }
    #[test]
    fn reject_bad_names() {
        for s in [
            ".",
            "..",
            "../etc/passwd",
            "/data",
            "a\0b",
            "a\nb",
            "",
            &"字".repeat(38),
        ] {
            assert!(blob(s).is_err())
        }
        for s in [
            "..",
            "@userdata",
            "cp-1-deadbeef-ff",
            "cp-02-00000000-0",
            "cp-2-00000000-00",
            "cp-2-00000000-61/y",
            "cp-2-deadbeef-61-extra",
            "cp-2-deadbeee-😀",
        ] {
            assert!(label(s).is_err())
        }
    }
}
