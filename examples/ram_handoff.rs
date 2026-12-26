// SPDX-License-Identifier: GPL-2.0-only
//! Replacement /init for QEMU tests only. Never included in the phone image.
//! Audit the parent mount table before reading the lab's volatile evidence.
use std::{
    fs::{self, File},
    io::{Read, Write},
};
fn main() {
    if std::process::id() != 1 || !std::path::Path::new("/canopy-guest").is_file() {
        eprintln!("requires the QEMU handoff test");
        std::process::exit(2)
    }
    // SAFETY: this disposable VM has a proc directory and no mounted procfs.
    assert_eq!(
        unsafe {
            libc::mount(
                c"proc".as_ptr(),
                c"/proc".as_ptr(),
                c"proc".as_ptr(),
                0,
                std::ptr::null(),
            )
        },
        0
    );
    let table = fs::read_to_string("/proc/self/mountinfo").unwrap();
    assert!(table.lines().all(|l| !l.contains(" - btrfs ")
        && !l.contains(" /data ")
        && !l.contains(" /canopy-lab ")));
    let mut ram = File::open("/dev/ram15").unwrap();
    let mut header = [0; 4096];
    ram.read_exact(&mut header).unwrap();
    let line = std::str::from_utf8(&header).unwrap().trim_end_matches('\0');
    println!("HANDOFF_CLEAR {line}");
    if !line.is_empty() {
        let record: serde_json::Value = serde_json::from_str(line).unwrap();
        let len = record["output_bytes"].as_u64().unwrap() as usize;
        assert!(len <= (8 << 20) - 4096);
        let mut data = vec![0; len];
        ram.read_exact(&mut data).unwrap();
        // Skip the long runs of zeros within Btrfs tree blocks to reduce UART time.
        let mut off = 0;
        while let Some(n) = data[off..].iter().position(|v| *v != 0) {
            off += n;
            let end = (off + 128).min(len);
            let block = &data[off..end];
            let last = block.iter().rposition(|&b| b != 0).unwrap();
            let s: String = block[..=last].iter().map(|b| format!("{b:02x}")).collect();
            println!("PAGE {off} {s}");
            off = end;
        }
    }
    println!("HANDOFF_DONE");
    std::io::stdout().flush().unwrap();
    unsafe {
        libc::reboot(libc::RB_POWER_OFF);
    }
    loop {
        std::thread::park();
    }
}
