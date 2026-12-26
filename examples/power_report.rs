// SPDX-License-Identifier: GPL-2.0-only
//! Self-contained, read-only viewer of the exported hardware evidence.
use serde_json::Value;
use std::{
    env,
    fs::File,
    io::{Error, Result, Write},
};
fn build() -> Result<String> {
    let data: Value =
        serde_json::from_str(include_str!("../evidence/device/rmx3701-autonomous.json"))?;
    if data["physical_userdata_replaced"] != false
        || data["hardware_power_removed"] != false
        || data["actual_abrupt_restarts"] != 4
        || data["events"].as_array().map(Vec::len) != Some(5)
    {
        return Err(Error::other(
            "review report scope after changing observations",
        ));
    }
    let raw = serde_json::to_string(&data)?
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026");
    Ok(include_str!("../docs/power.html.in").replacen("@@OBSERVATIONS@@", &raw, 1))
}
fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [dest] = args.as_slice() else {
        return Err(Error::other("power_report NEW_REPORT.html"));
    };
    let s = build()?;
    let mut f = File::create_new(dest)?;
    f.write_all(s.as_bytes())?;
    f.sync_all()
}
#[test]
fn embed_only_the_measured_record() {
    let s = build().unwrap();
    assert!(!s.contains("@@OBSERVATIONS@@"));
    assert!(!s.contains("<script src="));
    let raw = s
        .split_once("<script type=\"application/json\" id=\"observations\">")
        .unwrap()
        .1
        .split_once("</script>")
        .unwrap()
        .0;
    let data: Value = serde_json::from_str(raw).unwrap();
    assert_eq!(data["events"][3]["active_before"], 259);
    assert_eq!(data["events"][4]["restart"], 4);
}
