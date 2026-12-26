// SPDX-License-Identifier: GPL-2.0-only
//! Stage a private volume's compression rewrites on a writable clone.
//! One exchange publishes the entire batch. No path on live /data is accepted.
use super::*;

fn bit(policy: &str) -> Option<u32> {
    match policy {
        "zstd" => Some(8),
        "lzo" => Some(4),
        "zlib" => Some(2),
        _ => None,
    }
}

pub(super) fn eligible(policy: &str, file: &Usage) -> bool {
    bit(policy).is_some_and(|method| {
        file.logical > 0
            && file.stored > 0
            && !(file.methods == method && file.encoded >= file.logical)
    })
}

fn improves(method: u32, old: &Usage, new: &Usage) -> bool {
    new.logical == old.logical
        && new.stored < old.stored
        && new.encoded > 0
        && new.methods & method != 0
}

impl Volume {
    fn try_rewrite(&self, trial: &Fd, name: &str, old: &Usage, method: u32) -> Result<Option<u64>> {
        self.room(old.logical)?;
        let id = blob(name)?;
        let src = self.data.reader(&id)?;
        let meta = src.stat()?;
        let mut temp = trial.create(TEMP)?;
        self.copy_into(src, &mut temp)?;
        temp.set_modified(&meta)?;
        temp.sync_file()?;
        drop(temp);
        let candidate = trial.reader(TEMP)?;
        let measured = candidate.measure()?;
        equal_bytes(self.data.reader(&id)?, candidate)?;
        if improves(method, old, &measured) {
            trial.rename(TEMP, &id, 0)?;
            Ok(Some(measured.stored))
        } else {
            // Keep the original, including any shared extents.
            trial.unlink(TEMP)?;
            Ok(None)
        }
    }

    pub fn optimize(self, expected: &str, generation: &str, policy: &str) -> Result<Value> {
        self.private()?;
        let method = bit(policy).ok_or_else(|| invalid("choose a compression method"))?;
        let active = self.data.info()?;
        if expected != hex(&active.uuid)
            || generation != active.generation.to_string()
            || self.data.read_property()?.as_deref() != Some(policy)
        {
            return Err(invalid("volume changed since preview"));
        }
        if self.data.health()?["nestedSubvolumes"] != 0 {
            return Err(invalid("requires a volume without nested subvolumes"));
        }
        let files = self.files(&self.data)?;
        let candidates: Vec<_> = files
            .iter()
            .filter(|(_, usage, _)| eligible(policy, usage))
            .collect();
        let mut changes = Vec::new();
        let mut reduction = 0u64;
        let mut retained = None;
        let mut source = active.uuid;
        if let Some(largest) = candidates.iter().map(|(_, u, _)| u.logical).max() {
            self.room(largest)?;
            let (key, saved) = self.save("批量压缩前")?;
            #[cfg(all(feature = "fault-tests", target_os = "linux"))]
            interrupt_at("optimize_backup");
            let (base, _) = self.checked(&key, &hex(&saved.uuid))?;
            let planned = self.top.make_subvolume(PENDING, Some(&base), false)?;
            let trial = self.top.dir(PENDING)?;
            if planned.origin != saved.uuid || trial.read_property()?.as_deref() != Some(policy) {
                return Err(bad("compression trial origin or policy changed"));
            }
            for &(name, old, _) in &candidates {
                if let Some(bytes) = self.try_rewrite(&trial, name, old, method)? {
                    reduction += old.stored - bytes;
                    changes.push(json!({"name":name,"before":old.stored,"after":bytes}));
                }
                #[cfg(all(feature = "fault-tests", target_os = "linux"))]
                if changes.len() == 1 {
                    trial.sync_fs()?;
                    interrupt_at("optimize_partial");
                }
            }
            trial.sync_fs()?;
            drop(trial);
            drop(base);
            #[cfg(all(feature = "fault-tests", target_os = "linux"))]
            interrupt_at("optimize_staged");
            if changes.is_empty() {
                self.cleanup_private()?;
                // Only remove this operation's fresh, unmodified safety copy.
                self.delete_snapshot(&key, &hex(&saved.uuid))?;
            } else {
                self.top.rename(DATA, PENDING, 2)?;
                #[cfg(all(feature = "fault-tests", target_os = "linux"))]
                interrupt_at("optimize_exchange");
                self.top.sync_fs()?;
                #[cfg(all(feature = "fault-tests", target_os = "linux"))]
                interrupt_at("optimize_commit");
                retained = Some(key);
                source = planned.uuid;
            }
        }
        let active = Volume::open(self.top, None, false)?;
        if active.data.info()?.uuid != source {
            return Err(bad("wrong volume after compression"));
        }
        active.cleanup_private()?;
        let mut state = active.status(ACTIVE)?;
        let original: u64 = files.iter().map(|(_, u, _)| u.stored).sum();
        if state["stored"] != original - reduction || state["policy"] != policy {
            return Err(bad("unexpected compression result"));
        }
        state["optimization"] = json!({"policy":policy,"attempted":candidates.len(),
            "changed":changes.len(),"unchanged":files.len()-changes.len(),"changes":changes,
            "beforeStored":original,"afterStored":original-reduction,
            "reducedReferences":reduction,"backup":retained});
        Ok(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keep_only_strictly_smaller_results_in_the_requested_format() {
        let old = Usage {
            logical: 65536,
            stored: 65536,
            methods: 1,
            ..Usage::default()
        };
        assert!(eligible("zstd", &old));
        assert!(!eligible("none", &old));
        let mut new = Usage {
            logical: 65536,
            stored: 4096,
            methods: 8,
            encoded: 65536,
            ..Usage::default()
        };
        assert!(improves(8, &old, &new));
        assert!(!eligible("zstd", &new));
        assert!(!improves(4, &old, &new));
        new.logical -= 1;
        assert!(!improves(8, &old, &new));
        new.logical = old.logical;
        new.stored = old.stored;
        assert!(!improves(8, &old, &new));
    }
}
