// SPDX-License-Identifier: GPL-2.0-only
//! File comparison for the private volumes. The caller holds the image lock.
//! Equal lengths, timestamps or physical extent sizes do not prove byte equality.
use super::*;
use std::collections::BTreeMap;

type Pair = (Option<Usage>, Option<Usage>);

fn compact(entry: &Option<Usage>) -> Value {
    match entry {
        None => Value::Null,
        Some(u) => json!({"bytes":u.logical,"stored":u.stored,"encoded":u.encoded,
            "methods":u.methods,"extents":u.extents}),
    }
}

fn difference(pair: &Pair, same_data: impl FnOnce() -> Result<bool>) -> Result<&'static str> {
    Ok(match pair {
        (None, Some(_)) => "added",
        (Some(_), None) => "removed",
        (Some(a), Some(b)) => {
            if a.logical != b.logical || !same_data()? {
                "modified"
            } else if (a.stored, a.encoded, a.methods, a.extents)
                != (b.stored, b.encoded, b.methods, b.extents)
            {
                "storage"
            } else {
                "same"
            }
        }
        _ => return Err(bad("absent comparison pair")),
    })
}

impl Volume {
    pub fn compare(&self, key: &str, uuid: &str, target: Option<(&str, &str)>) -> Result<Value> {
        self.private()?;
        let (snapshot, _) = self.checked(key, uuid)?;
        let second = target
            .map(|(name, other_uuid)| self.checked(name, other_uuid))
            .transpose()?;
        if target.is_some_and(|(_, other_uuid)| other_uuid == uuid) {
            return Err(invalid("choose two different snapshots"));
        }
        let right = second.as_ref().map_or(&self.data, |(dir, _)| dir);
        let mut pairs = BTreeMap::<String, Pair>::new();
        let (mut old_total, mut new_total) = (Usage::default(), Usage::default());
        for (name, usage, _) in self.files(&snapshot)? {
            old_total.add(&usage);
            pairs.entry(name).or_default().0 = Some(usage);
        }
        for (name, usage, _) in self.files(right)? {
            new_total.add(&usage);
            pairs.entry(name).or_default().1 = Some(usage);
        }
        let mut changes = Vec::new();
        let mut counts = json!({"same":0,"added":0,"removed":0,"modified":0,"storage":0});
        for (name, pair) in pairs {
            let kind = difference(&pair, || {
                let id = blob(&name)?;
                bytes_match(snapshot.reader(&id)?, right.reader(&id)?)
            })?;
            counts[kind] = json!(counts[kind].as_u64().unwrap_or(0) + 1);
            if kind != "same" {
                changes.push(json!({"name":name,"kind":kind,"before":compact(&pair.0),"current":compact(&pair.1)}));
            }
        }
        let mut state = self.status(key)?;
        state["comparison"] = json!({
            "uuid":uuid,"counts":counts,"changes":changes,
            "target":target.map_or(ACTIVE,|pair|pair.0),
            "targetUuid":target.map(|pair|pair.1),
            "beforeBytes":old_total.logical,"currentBytes":new_total.logical,
            "beforeStored":old_total.stored,"currentStored":new_total.stored,
            "beforePolicy":snapshot.read_property()?.as_deref().unwrap_or("none"),
            "currentPolicy":right.read_property()?.as_deref().unwrap_or("none")
        });
        Ok(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn file(size: u64, stored: u64) -> Option<Usage> {
        Some(Usage {
            logical: size,
            stored,
            ..Usage::default()
        })
    }
    #[test]
    fn disjoint_names_and_different_sizes_do_not_need_reads() {
        let skip = || panic!("unexpected read");
        assert_eq!(difference(&(None, file(1, 1)), skip).unwrap(), "added");
        assert_eq!(difference(&(file(0, 0), None), skip).unwrap(), "removed");
        assert_eq!(
            difference(&(file(1, 1), file(2, 1)), skip).unwrap(),
            "modified"
        );
        assert!(difference(&(None, None), skip).is_err());
    }
    #[test]
    fn compare_content_before_reporting_layout() {
        let a = (file(42, 42), file(42, 42));
        let b = (file(42, 42), file(42, 16));
        assert_eq!(difference(&a, || Ok(false)).unwrap(), "modified");
        assert_eq!(difference(&b, || Ok(false)).unwrap(), "modified");
        assert_eq!(difference(&a, || Ok(true)).unwrap(), "same");
        assert_eq!(difference(&b, || Ok(true)).unwrap(), "storage");
        assert!(difference(&b, || err(libc::EIO)).is_err());
    }
}
