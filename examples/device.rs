// SPDX-License-Identifier: GPL-2.0-only
//! Targeted, read-only Android storage preflight. No partition reads, remounts,
//! privilege changes, arbitrary commands or serial numbers in the JSON report.
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    env,
    io::{self, Result},
    process::Command,
};

const COLLECT: &str = r#"
echo "kernel=$(uname -r)"
echo "page=$(getconf PAGE_SIZE 2>/dev/null)"
echo "model=$(getprop ro.product.model)"
echo "framework=$(getprop ro.build.version.release)"
echo "api=$(getprop ro.build.version.sdk)"
echo "initial=$(getprop ro.product.first_api_level)"
echo "crypto=$(getprop ro.crypto.state)"
echo "type=$(getprop ro.crypto.type)"
echo "metadata=$(getprop ro.crypto.metadata.enabled)"
echo "virtual_ab=$(getprop ro.virtual_ab.enabled)"
echo "enforcement=$(getenforce 2>/dev/null)"
if [ -r /proc/filesystems ];then
    if grep -qw btrfs /proc/filesystems;then echo driver=yes;else echo driver=no;fi
fi
if [ -r /proc/self/mounts ];then
    awk '$2 == "/data" {print "filesystem=" $3;exit}' /proc/self/mounts
fi
if [ -r /proc/config.gz ];then
    zcat /proc/config.gz 2>/dev/null |
      grep -E '^(# )?CONFIG_(BTRFS_FS|BTRFS_FS_POSIX_ACL|FS_VERITY|FS_ENCRYPTION|FS_ENCRYPTION_INLINE_CRYPT|DM_DEFAULT_KEY|DM_BOW|BLK_DEV_LOOP)(=| is not set)' |
      sed -e 's/^# CONFIG_/CONFIG_/' -e 's/ is not set$/=n/'
fi
for f in /vendor/etc/fstab.* /odm/etc/fstab.* /system/etc/fstab.*; do
    [ -f "$f" ] && [ -r "$f" ] || continue
    awk '!/^ *#/ && $2 == "/data" {
      printf "entry=%s", $3
      n=split($4 "," $5,a,",")
      for(i=1;i<=n;i++){
        if (a[i] ~ /^(inlinecrypt|fscompress|formattable|resize|quota|check|checkpoint=fs|checkpoint=block|latemount)$/)
          printf " %s",a[i]
        if (a[i] ~ /^fileencryption=/){
          printf " fbe"
          if (a[i] ~ /inlinecrypt_optimized/)printf " iv_ino_lblk_64"
          if (a[i] ~ /emmc_optimized/)printf " iv_ino_lblk_32"
          if (a[i] ~ /wrappedkey/)printf " wrapped_files"
        }
        if (a[i] ~ /^metadata_encryption=/){
          printf " metadata"
          if (a[i] ~ /wrappedkey/)printf " wrapped_metadata"
        }
      }
      print ""
    }' "$f" 2>/dev/null
done
exit 0
"#;

fn report(input: &str) -> Result<Value> {
    let mut config = BTreeMap::<&str, &str>::new();
    let mut props = BTreeMap::<&str, &str>::new();
    let mut fstab = Vec::new();
    let mut blocked = Vec::new();
    for line in input.lines() {
        let Some((key, v)) = line.split_once('=') else {
            continue;
        };
        if v.is_empty() {
            continue;
        }
        match key {
            "entry" => {
                let flags: Vec<_> = v.split_whitespace().collect();
                fstab.push(flags);
            }
            "model" | "kernel" | "page" | "framework" | "api" | "initial" | "crypto" | "type"
            | "metadata" | "virtual_ab" | "enforcement" | "driver" | "filesystem" => {
                props.insert(key, v);
            }
            k if k.starts_with("CONFIG_") && matches!(v, "y" | "m" | "n") => {
                config.insert(k, v);
            }
            _ => {}
        }
    }
    if !props.contains_key("kernel") {
        return Err(io::Error::other("device response lacks kernel release"));
    }
    fstab.sort();
    fstab.dedup();
    let needs = |flag: &str| fstab.iter().any(|r| r.contains(&flag));
    if props.get("driver") != Some(&"yes") {
        blocked.push("kernel_driver_missing_or_unknown");
    }
    if props.get("filesystem") != Some(&"btrfs") {
        blocked.push("system_data_not_provisioned_or_unknown");
    }
    if fstab.is_empty() {
        blocked.push("fstab_not_visible_or_unknown");
    }
    if props.get("type") == Some(&"file") || needs("fbe") {
        blocked.push("verify_fscrypt_per_user_and_key_lifecycle");
    }
    if needs("iv_ino_lblk_64") || needs("iv_ino_lblk_32") {
        blocked.push("incompatible_iv_flags_for_experimental_extent_policy");
    }
    if needs("wrapped_files") || needs("wrapped_metadata") {
        blocked.push("hardware_wrapped_keys_unvalidated");
    }
    if needs("checkpoint=fs") {
        blocked.push("filesystem_checkpoint_adapter_required");
    }
    if needs("quota") {
        blocked.push("verify_android_quota_apis");
    }
    if needs("fscompress") {
        blocked.push("replace_f2fs_specific_compression_in_rom");
    }
    Ok(
        json!({"device":props,"visible_config":config,"visible_data_entries":fstab,"review":blocked,
       "scope":"read-only preflight, fstab entries may include alternatives",
       "production_migration_certified":false}),
    )
}
fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    let [serial] = &args[..] else {
        return Err(io::Error::other("specify one authorized ADB serial"));
    };
    if serial.trim().is_empty() || serial.starts_with('-') {
        return Err(io::Error::other("invalid serial"));
    }
    let output = Command::new("adb")
        .args(["-s", serial, "shell", "-T", COLLECT])
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other(
            "cannot read device, verify ADB authorization",
        ));
    }
    let state = report(&String::from_utf8_lossy(&output.stdout))?;
    println!("{}", serde_json::to_string_pretty(&state)?);
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn absent_visibility_is_unknown() {
        let state = report("kernel=6.12\nmodel=Example\nserial=private\n").unwrap();
        assert_eq!(state["review"].as_array().unwrap().len(), 3);
        assert!(!state.to_string().contains("private"));
    }
    #[test]
    fn matching_a_driver_alone_cannot_authorize_conversion() {
        let s=report("kernel=5.10\ndriver=yes\nfilesystem=f2fs\nentry=f2fs fbe wrapped_files iv_ino_lblk_64 checkpoint=fs quota\n").unwrap();
        assert_eq!(s["production_migration_certified"], false);
        assert!(s.to_string().contains("hardware_wrapped_keys_unvalidated"));
    }
}
