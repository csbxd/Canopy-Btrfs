// SPDX-License-Identifier: GPL-2.0-only
//! Deterministic non-sensitive input for compression tests. Output to a pipe.
use std::io::{self, Write};
fn main() -> io::Result<()> {
    let mut data = Vec::with_capacity(4 << 20);
    for i in 0u64.. {
        writeln!(
            data,
            "t={:09} component=storage user={} object=/assets/chunk-{:05} bytes={} result={} elapsed_us={}",
            50 + i * 7,
            i % 11,
            (i * 257) % 16381,
            4096 << ((i / 13) % 5),
            if i % 87 == 0 { "retry" } else { "ok" },
            (i * 43) % 9871
        )?;
        if data.len() >= 4 << 20 {
            break;
        }
    }
    io::stdout().lock().write_all(&data[..4 << 20])
}
