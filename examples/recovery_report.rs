// SPDX-License-Identifier: GPL-2.0-only
//! Assemble a self-contained report from committed Android and Linux results.
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{self, Error, Result, Write},
    path::Path,
};

fn read(name: &str) -> Result<Value> {
    let file = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("evidence")
        .join(format!("{name}.json"));
    Ok(serde_json::from_slice(&fs::read(file)?)?)
}

fn build() -> Result<String> {
    let repeated = read("recovery/consecutive")?;
    let mut normal = Vec::new();
    let mut trials = Vec::new();
    for version in ["66", "612", "618"] {
        for file in [
            format!("ack-{version}"),
            format!("cache-{version}-loss"),
            format!("cache-{version}-partial"),
        ] {
            let r = read(&format!("recovery/{file}"))?;
            normal.push(json!({"file":file,"kernel":r["interrupted_boot"]["kernel"],
                "boot":r["interrupted_boot"],"recovery":r["runs"][1]["sqlite_recovery"],
                "notreelog":r["notreelog"],"replay":r["tree_log_replay_observed"]}));
        }
        let r = read(&format!("recovery/trial-{version}"))?;
        trials.push(json!({"file":format!("trial-{version}"),"kernel":r["runs"][0]["kernel"],"runs":r["runs"]}));
    }
    let data = json!({"cycle":repeated,"single":normal,"trials":trials,
        "phone":read("device/rmx3701-recovery")?,"mirror":read("recovery/mirror")?,
        "offline":[read("recovery/offline-nine")?,read("recovery/offline-510")?],
        "failures":[read("recovery/negative-nine")?,read("recovery/negative-510")?]});
    let source = include_str!("../docs/recovery.html.in");
    if source.matches("@@DATA@@").count() != 1 {
        return Err(Error::other("invalid recovery report template"));
    }
    Ok(source.replace("@@DATA@@", &data.to_string().replace('<', "\\u003c")))
}

fn main() -> Result<()> {
    let markup = build()?;
    match env::args_os().nth(1) {
        Some(path) => {
            fs::File::create_new(path)?.write_all(markup.as_bytes())?;
            eprintln!("Recovery report: {} bytes", markup.len());
        }
        None => io::stdout().lock().write_all(markup.as_bytes())?,
    }
    Ok(())
}
#[test]
fn embeds_no_external_programs() {
    let page = build().unwrap();
    assert!(!page.contains("@@DATA@@") && !page.contains("<script src"));
    assert_eq!(page.matches("</script>").count(), 2);
}
