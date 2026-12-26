// SPDX-License-Identifier: GPL-2.0-only
//! Build the offline RMX3701 evidence viewer. No phone or network access.
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{Error, Result, Write},
    path::Path,
};
fn read(rel: &str) -> Result<Value> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("evidence")
        .join(rel);
    Ok(serde_json::from_slice(&fs::read(p)?)?)
}
fn render() -> Result<String> {
    let phone = read("device/rmx3701-startup.json")?;
    let ack = read("recovery/startup-ack.json")?;
    if phone["physical_userdata_replaced"] != false
        || phone["hardware_power_cut"] != false
        || phone["runs"].as_array().map(Vec::len) != Some(12)
        || ack["sequences"].as_array().map(Vec::len) != Some(10)
    {
        return Err(Error::other("scope or experiment count changed"));
    }
    let content = serde_json::to_string(&json!({"phone":phone,"ack":ack}))?
        .replace('&', "\\u0026")
        .replace('<', "\\u003c")
        .replace('>', "\\u003e");
    Ok(include_str!("../docs/startup.html.in").replacen("@@EVIDENCE@@", &content, 1))
}
fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [path] = args.as_slice() else {
        return Err(Error::other("startup_report NEW_REPORT.html"));
    };
    let page = render()?;
    let mut output = fs::File::create_new(path)?;
    output.write_all(page.as_bytes())?;
    output.sync_all()
}
#[test]
fn all_data_inline() {
    let text = render().unwrap();
    assert!(!text.contains("@@EVIDENCE@@"));
    assert!(!text.contains("<script src="));
    let payload = text
        .split_once(r#"<script type="application/json" id="evidence">"#)
        .unwrap()
        .1
        .split_once("</script>")
        .unwrap()
        .0;
    let data: Value = serde_json::from_str(payload).unwrap();
    assert_eq!(data["phone"]["runs"][11]["result"]["recovered_rows"], 256);
    assert_eq!(data["ack"]["boots"], 260);
}
