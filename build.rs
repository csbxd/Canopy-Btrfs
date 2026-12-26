// SPDX-License-Identifier: GPL-2.0-only
fn main() {
    println!("cargo:rerun-if-changed=lab/mkimage.sh");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var_os("CARGO_FEATURE_EMBEDDED").is_some() {
        pack_seed();
    }
    println!("cargo:rerun-if-env-changed=CANOPY_LKL_LIB");
    if std::env::var_os("CARGO_FEATURE_LKL").is_some() {
        let dir = std::env::var("CANOPY_LKL_LIB")
            .expect("first build lab/host.sh, then set CANOPY_LKL_LIB");
        println!("cargo:rerun-if-changed={dir}/libcanopy_lkl.a");
        println!("cargo:rustc-link-search=native={dir}");
        println!("cargo:rustc-link-lib=static=canopy_lkl");
    }
    if std::env::var("CARGO_CFG_TARGET_OS").unwrap() == "android" {
        println!("cargo:rustc-link-arg=-Wl,-z,max-page-size=16384");
    }
}

// A fresh regular-file template per build, no formatter or device argument on
// Android. Handoff only the non-zero sectors to keep the APK and writes small.
fn pack_seed() {
    use std::{
        env,
        fs::{self, File},
        io::{Read, Write},
        path::PathBuf,
        process::Command,
    };
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let tmp = out.join("empty.tmp");
    let _ = fs::remove_file(&tmp);
    let status = Command::new("bash")
        .arg("lab/mkimage.sh")
        .arg(&tmp)
        .arg("512")
        .status()
        .unwrap();
    assert!(status.success(), "could not make empty Btrfs image");
    let mut seed = File::create(out.join("seed")).unwrap();
    let mut disk = File::open(&tmp).unwrap();
    let mut buf = vec![0u8; 1024 * 1024];
    for chunk in 0..512u32 {
        disk.read_exact(&mut buf).unwrap();
        for (i, sector) in buf.as_chunks::<4096>().0.iter().enumerate() {
            if sector.iter().any(|b| *b != 0) {
                seed.write_all(&(chunk * 256 + i as u32).to_le_bytes())
                    .unwrap();
                seed.write_all(sector).unwrap();
            }
        }
    }
    fs::remove_file(tmp).unwrap();
}
