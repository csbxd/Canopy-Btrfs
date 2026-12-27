// SPDX-License-Identifier: GPL-2.0-only
//! Executable specification of a capacity handoff. Integers only.
//! No observation here can modify a partition, create a device or authorize a boot.
use canopy::split::{Layout, SIZE, TAIL};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pair {
    f: u64,
    b: u64,
}
impl Pair {
    fn smaller(self, other: Self) -> Self {
        Self {
            f: self.f.min(other.f),
            b: self.b.min(other.b),
        }
    }
    fn fits(self, bounds: Self) -> bool {
        self.f <= bounds.f && self.b <= bounds.b
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct View {
    ranges: Pair,
    filesystems: Pair,
}
impl View {
    fn from(layout: Layout) -> Self {
        let b = layout.btrfs_bytes();
        Self {
            ranges: Pair {
                f: layout.f2fs_bytes(),
                b,
            },
            filesystems: Pair {
                f: layout.projected_f2fs(),
                b,
            },
        }
    }
    fn disjoint(self) -> bool {
        // F2FS starts at the low end. Btrfs chunks are anchored at the high end.
        let tail = if self.ranges.b == 0 { 0 } else { TAIL };
        self.filesystems.f != 0
            && self.filesystems.fits(self.ranges)
            && self
                .ranges
                .f
                .checked_add(self.ranges.b)
                .is_some_and(|used| used <= SIZE - tail)
    }
}

/// A durable record may lag exactly one phase. The next state must be recorded
/// and verified before any further change. An unknown state requires inspection.
#[derive(Debug, PartialEq, Eq)]
enum Match {
    AtRecord,
    OneStepAhead,
    Stop,
}

#[derive(Clone, Copy)]
struct Transfer {
    views: [View; 5],
}
impl Transfer {
    /// 'floor' models independently verified minimums (pinned data, snapshots,
    /// metadata, relocation workspace and the requested free-space margin).
    /// The Android app has no such proof. This constructor is host-only.
    fn new(from: Layout, to: Layout, floor: Option<Pair>) -> Option<Self> {
        let old = View::from(from);
        let new = View::from(to);
        let floor = floor?;
        if old == new
            || new.ranges.b == 0
            || floor.f == 0
            || (old.ranges.b > 0 && floor.b == 0)
            || !floor.fits(old.filesystems)
            || !floor.fits(new.filesystems)
        {
            return None;
        }
        let small = old.filesystems.smaller(new.filesystems);
        let views = [
            old,
            View {
                ranges: old.ranges,
                filesystems: small,
            },
            // No one may address the released region here.
            View {
                ranges: old.ranges.smaller(new.ranges),
                filesystems: small,
            },
            View {
                ranges: new.ranges,
                filesystems: small,
            },
            new,
        ];
        views.iter().all(|v| v.disjoint()).then_some(Self { views })
    }

    /// Assume a validated, independent record binding the exact transaction,
    /// generation, device, filesystem identities and ordered chunk map. A fresh
    /// read must independently confirm quiescence and both filesystem sizes.
    fn reconcile(&self, record: usize, observed: View, verified: bool) -> Match {
        if !verified || !observed.disjoint() || record >= self.views.len() {
            return Match::Stop;
        }
        if self.views[record] == observed {
            Match::AtRecord
        } else if self.views.get(record + 1) == Some(&observed) {
            Match::OneStepAhead
        } else {
            Match::Stop
        }
    }
}

pub fn verify(max: u64) -> Value {
    let mut transfers = 0u64;
    let mut cuts = 0u64;
    // These floors exercise all geometric transitions only. They are not live
    // minimum filesystem sizes and cannot make a requested layout executable.
    for from in 0..=max {
        for to in 1..=max {
            if from == to {
                continue;
            }
            let floor = Pair {
                f: 1,
                b: u64::from(from > 0),
            };
            let model = Transfer::new(
                Layout::new(from).unwrap(),
                Layout::new(to).unwrap(),
                Some(floor),
            )
            .unwrap();
            transfers += 1;
            let old = model.views[0];
            let new = model.views[4];
            assert_eq!(model.views[2].ranges, old.ranges.smaller(new.ranges));
            for (index, &view) in model.views.iter().enumerate() {
                assert!(view.disjoint());
                assert_eq!(model.reconcile(index, view, true), Match::AtRecord);
                assert_eq!(model.reconcile(index, view, false), Match::Stop);
                cuts += 1;
                if index > 0 {
                    assert_eq!(model.reconcile(index - 1, view, true), Match::OneStepAhead);
                    assert_eq!(
                        model.reconcile(index, model.views[index - 1], true),
                        Match::Stop
                    );
                    cuts += 1;
                }
            }
        }
    }
    json!({"kind":"integer-model-only","transactions":transfers,"cuts":cuts,"maxGiB":max})
}

#[cfg(test)]
mod tests {
    use super::*;
    use canopy::split::{BLOCK, GIB, RESERVE, START};
    fn plan(n: u64) -> Layout {
        Layout::new(n).unwrap()
    }

    #[test]
    fn stale_missing_or_pinned_data_prevents_reassignment() {
        let old = plan(256);
        let new = plan(128);
        let request = |floor| Transfer::new(old, new, floor);
        assert!(request(None).is_none());
        assert!(request(Some(Pair { f: RESERVE, b: 0 })).is_none());
        assert!(
            request(Some(Pair {
                f: RESERVE,
                b: 128 * GIB + BLOCK
            }))
            .is_none()
        );
        let floor = Some(Pair {
            f: RESERVE,
            b: 128 * GIB,
        });
        let tx = request(floor).unwrap();
        assert!(Transfer::new(old, plan(0), floor).is_none());
        assert!(Transfer::new(old, old, floor).is_none());
        assert!(
            Transfer::new(
                old,
                plan(512),
                Some(Pair {
                    f: plan(512).projected_f2fs() + BLOCK,
                    b: GIB
                })
            )
            .is_none()
        );
        assert_eq!(tx.reconcile(usize::MAX, tx.views[1], true), Match::Stop);
        assert_eq!(tx.reconcile(0, tx.views[2], true), Match::Stop);
        let mut overlap = tx.views[0];
        overlap.ranges.f = tx.views[4].ranges.f;
        assert!(!overlap.disjoint());
        assert_eq!(tx.reconcile(0, overlap, true), Match::Stop);
        let mut extended = tx.views[2];
        extended.filesystems.b += BLOCK;
        assert_eq!(tx.reconcile(1, extended, true), Match::Stop);
        assert_eq!(tx.reconcile(3, tx.views[2], true), Match::Stop);
    }

    #[test]
    fn handback_keeps_the_first_logical_chunk_and_places_released_space_in_neither_map() {
        let floor = Some(Pair {
            f: RESERVE,
            b: 32 * GIB,
        });
        let a = plan(128);
        let b = plan(256);
        let ab = Transfer::new(a, b, floor).unwrap();
        let ba = Transfer::new(b, a, floor).unwrap();
        assert_eq!(ab.views[2], ba.views[2]);
        assert_eq!(ab.views[4], ba.views[0]);
        assert_eq!(ab.views[0], ba.views[4]);
        assert_eq!(a.physical_chunk(0), b.physical_chunk(0));
        assert_eq!(
            START + ab.views[2].ranges.f,
            b.physical_chunk(255).unwrap().start
        );
        assert_eq!(
            a.physical_chunk(127).unwrap().start - (START + ba.views[2].ranges.f),
            128 * GIB
        );
    }

    #[test]
    fn first_allocation_stops_on_an_unexpected_superblock_result() {
        let t = Transfer::new(plan(0), plan(256), Some(Pair { f: RESERVE, b: 0 })).unwrap();
        assert_eq!(t.views[0].ranges.f, SIZE);
        assert_eq!(t.views[2].ranges.b, 0);
        assert_eq!(t.views[3].filesystems.b, 0);
        assert_eq!(t.views[3].ranges.b, 256 * GIB);
        let mut unexpected = t.views[1];
        unexpected.filesystems.f -= 271 * BLOCK;
        assert_eq!(t.reconcile(0, unexpected, true), Match::Stop);
        let mut during = t.views[3];
        during.filesystems.b = BLOCK;
        assert_eq!(t.reconcile(3, during, true), Match::Stop);
    }
    #[test]
    fn all_observed_steps() {
        let r = verify(883);
        assert_eq!(r["transactions"], 779689);
        assert_eq!(r["cuts"], 7017201);
    }
}
