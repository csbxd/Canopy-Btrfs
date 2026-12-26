// SPDX-License-Identifier: GPL-2.0-only
fn main() {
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
