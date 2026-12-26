// SPDX-License-Identifier: GPL-2.0-only
//! Keep markers live next to, never in, the read-only subvolumes.  A marker
//! belongs to a UUID, so identical snapshot labels cannot inherit it.
use super::*;

const KEPT: &str = "kept";

impl Volume {
    fn keep_directory(&self) -> Result<Option<Fd>> {
        let dir = match self.history.dir(KEPT) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            other => other?,
        };
        let st = dir.stat()?;
        if st.ino == 256 || st.uid != 0 || st.mode & 0o077 != 0 || dir.fsid()? != self.top.fsid()? {
            return Err(bad("unexpected keep directory"));
        }
        Ok(Some(dir))
    }

    pub(super) fn kept_snapshots(&self) -> Result<std::collections::BTreeSet<String>> {
        let mut ids = std::collections::BTreeSet::new();
        if let Some(folder) = self.keep_directory()? {
            for id in folder.names(SNAP_LIMIT + 16)? {
                if id.len() != 32
                    || !id
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                {
                    return Err(bad("invalid keep marker name"));
                }
                let st = folder.reader(&id)?.stat()?;
                if st.size != 0 || st.uid != 0 || st.mode & 0o077 != 0 {
                    return Err(bad("invalid keep marker"));
                }
                ids.insert(id);
            }
        }
        Ok(ids)
    }

    pub fn set_kept(&self, name: &str, expected: &str, keep: bool) -> Result<()> {
        let (_, info) = self.checked(name, expected)?;
        let id = hex(&info.uuid);
        if self.kept_snapshots()?.contains(&id) == keep {
            return Ok(());
        }
        if keep {
            try_existing(self.history.mkdir(KEPT))?;
        }
        let folder = self
            .keep_directory()?
            .ok_or_else(|| bad("missing keep directory"))?;
        if keep {
            folder.create(&id)?.sync_file()?;
        } else {
            folder.unlink(&id)?;
        }
        self.history.sync_fs()?;
        if self.kept_snapshots()?.contains(&id) != keep {
            return Err(bad("keep marker verification failed"));
        }
        Ok(())
    }
}
