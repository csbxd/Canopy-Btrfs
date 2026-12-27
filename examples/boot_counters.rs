// SPDX-License-Identifier: GPL-2.0-only
//! Print only the public aggregate measurements for a complete boot sample.
//! Read stdin on the host, or the root-only observer file on the device.
use canopy::boot_observation;
use serde_json::json;
use std::io::{self, Read};

fn main() -> io::Result<()> {
    let measurement = if cfg!(target_os = "android") {
        boot_observation::read()?
    } else {
        let mut raw = String::new();
        io::stdin().take(32769).read_to_string(&mut raw)?;
        boot_observation::parse(&raw).ok_or_else(|| io::Error::other("invalid observation"))?
    };
    let rows = measurement["rows"].as_array().unwrap();
    let first = rows.iter().position(|r| r[1] != 0);
    let sample = [128, 255, 256, 257, 512]
        .map(|k| json!({"btrfsGiB":k,"nonempty":rows[k][0],"validBytes":rows[k][1]}));
    println!(
        "{}",
        json!({"mode":measurement["kind"],"active":measurement["active"],"sequence":measurement["sequence"],"previous":measurement["previous"],"unanimous":measurement["unanimous"],"ranges":rows.len(),"firstOccupied":first,
        "beforePublicationNs":measurement["ufsNs"],"atMountNs":measurement["mountNs"],
        "scanNs":measurement["scanNs"],"cleanUnmount":measurement["cleanUnmount"],
        "needsReview":measurement["needsReview"],"selected":sample})
    );
    Ok(())
}
