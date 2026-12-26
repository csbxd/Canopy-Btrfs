// SPDX-License-Identifier: GPL-2.0-only
pub(super) fn empty_data(table: &str) -> bool {
    !table.is_empty()
        && table.lines().all(|l| {
            l.split_whitespace()
                .nth(4)
                .is_some_and(|m| m != "/data" && !m.starts_with("/data/"))
        })
}
