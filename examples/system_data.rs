// SPDX-License-Identifier: GPL-2.0-only
//! Observe the actual Android /data. No su, device writes, key access,
//! materialized images, private test mounts or attempts to change the ROM.
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    env,
    io::{Error, Result},
    process::{Command, ExitCode},
};

const COLLECT: &str = r#"
set -eu
test "$(getprop ro.product.model)" = RMX3701
echo "model=RMX3701"
echo "build=$(getprop ro.build.display.id)"
echo "kernel=$(uname -r)"
echo "complete=$(getprop sys.boot_completed)"
echo "casefold=$(getprop external_storage.casefold.enabled)"
echo "driver=$(grep -wc btrfs /proc/filesystems || true)"
echo "start=$(cat /proc/1/stat | awk '{print $22}')"
physical=$(readlink -f /dev/block/by-name/userdata)
test "$physical" = "$(readlink -f /dev/block/bootdevice/by-name/userdata)"
test -b "$physical"
leaf=${physical##*/}
case "$leaf" in sd[a-z][0-9]*) ;; *) exit 20;; esac
grep -qx 'PARTNAME=userdata' "/sys/class/block/$leaf/uevent"
echo "physical=$leaf"
echo "physical_sectors=$(cat /sys/class/block/$leaf/size)"
echo "physical_sector_size=$(cat /sys/class/block/${leaf%%[0-9]*}/queue/logical_block_size)"
for name in init vold system_server zygote64;do
    if test "$name" = init; then pid=1; else pid=$(pidof "$name");fi
    case "$pid" in ""|*[!0-9]*) exit 21;;esac
    proc="/proc/$pid"
    record=$(awk '$5=="/data" { n++; for (i=7; i<=NF; i++) if ($i=="-") {
        if ($4!="/" && $4!="/@userdata") $4="other-root";
        print $3,$4,$(i+1),$(i+2),($6~/^rw(,|$)/?"rw":"ro");break
    }} END{if(n!=1) exit 22}' "$proc/mountinfo")
    set -- $record
    test "$#" = 5
    node=$(readlink -f "$4")
    test -b "$node"
    dev=${node##*/}
    case "$dev" in dm-[0-9]*|sd[a-z][0-9]*|loop[0-9]*) ;; *) exit 23;;esac
    magic=$(stat -f -c %t "$proc/root/data")
    echo "$name=$1 $2 $3 $dev $5 $magic"
    if test "$name" = init;then drive=$dev;fi
done
echo "sectors=$(cat /sys/class/block/$drive/size)"
if test "$drive" = "$leaf";then
    echo direct_slave=physical
elif test -r "/sys/class/block/$drive/dm/name" && test "$(cat /sys/class/block/$drive/dm/name)" = userdata;then
    set -- /sys/class/block/"$drive"/slaves/*
    if test "$#" = 1 && test -e "$1" && test "${1##*/}" = "$leaf";then echo direct_slave=userdata_mapper;else echo direct_slave=other;fi
else echo direct_slave=other;fi
matches=0
for device in /sys/fs/btrfs/*/devices/"$drive"; do
    test -e "$device" || continue
    set -- "${device%/*}"/*
    if test "$#" = 1;then matches=$((matches+1));fi
done
echo "single_btrfs_device_match=$matches"
f=/vendor/etc/fstab.qcom
awk '!/^[ 	]*#/ && $2=="/data" {
  n++; if($3=="btrfs") b++;if($3=="f2fs") f++;
  if($1=="/dev/block/bootdevice/by-name/userdata"||$1=="/dev/block/by-name/userdata")u++;
  split($4 "," $5,fields,",");
  for(i in fields) {
    split(fields[i],pair,"=");
    if (pair[1]~/^(quota|inlinecrypt|fscompress|latemount|formattable|resize|check|fileencryption|metadata_encryption)$/)seen[pair[1]]=1;
    if (fields[i]=="checkpoint=fs")seen["checkpoint_fs"]=1;
    if (fields[i]=="subvol=@userdata")seen["explicit_subvolume"]=1;
  }
} END{print "entries="n+0; print "btrfs_records="b+0;print "f2fs_records="f+0;print "userdata_records="u+0;
for(i in seen)print "option_"i"=1"}' "$f"
awk '$1=="mount_all" && $2=="/vendor/etc/fstab.qcom" && $3=="--late"{print "vendor_late_line="NR}' /vendor/etc/init/hw/init.target.rc
awk '$1=="installkey" && $2=="/data" {print "policy_init_line="NR}
     $1=="init_user0"{print "user0_line="NR}
     $1=="mkdir" && $2~/^\/data\// {for(i=3;i<=NF;i++){if($i=="encryption=Require")r++; if($i=="encryption=DeleteIfNecessary")d++;}}
     END{print "required_directories="r+0;print "conditional_directories="d+0}' /system/etc/init/hw/init.rc
echo "end=$(cat /proc/1/stat | awk '{print $22}')"
echo "final=$(getprop sys.boot_completed)"
"#;

fn require(ok: bool, why: &str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(Error::other(why.to_string()))
    }
}
const WATCH: [&str; 4] = ["init", "vold", "system_server", "zygote64"];
fn assemble(source: &str) -> Result<Value> {
    let mut items = BTreeMap::new();
    for line in source.lines() {
        let (k, v) = line
            .split_once('=')
            .ok_or_else(|| Error::other("bad device field"))?;
        require(items.insert(k, v).is_none(), "ambiguous device observation")?;
    }
    let get = |k: &str| {
        items
            .get(k)
            .copied()
            .ok_or_else(|| Error::other(format!("missing {k}")))
    };
    let num = |k: &str| -> Result<u64> {
        get(k)?
            .parse()
            .map_err(|_| Error::other(format!("invalid {k}")))
    };
    require(
        get("model")? == "RMX3701"
            && get("complete")? == "1"
            && get("final")? == "1"
            && num("start")? == num("end")?,
        "require a stable, completed RMX3701 boot",
    )?;
    let mut views = json!({});
    let mut equal = true;
    let mut btrfs = true;
    for proc in WATCH {
        let v = get(proc)?;
        let pieces: Vec<_> = v.split_whitespace().collect();
        let [number, root, kind, dev, mode, magic] = pieces.as_slice() else {
            return Err(Error::other("incomplete data view"));
        };
        require(
            matches!(*kind, "btrfs" | "ext4" | "f2fs") && matches!(*mode, "rw" | "ro"),
            "unrecognized data mount",
        )?;
        require(
            number
                .split_once(':')
                .is_some_and(|(a, b)| a.parse::<u32>().is_ok() && b.parse::<u32>().is_ok()),
            "bad major/minor pair",
        )?;
        btrfs &= *kind == "btrfs"
            && magic.eq_ignore_ascii_case("9123683e")
            && *mode == "rw"
            && matches!(*root, "/" | "/@userdata")
            && !dev.starts_with("loop");
        equal &= v == get("init")?;
        views[proc] = json!({"dev":number,"root":root,"filesystem":kind,"block":dev,"mode":mode,"statfs_magic":magic});
    }
    let size = num("physical_sectors")?;
    let transport = get("direct_slave")?;
    let init = views["init"]["block"].as_str().unwrap();
    let physical = get("physical")?;
    let origin = match transport {
        "physical" => init == physical,
        "userdata_mapper" => init
            .strip_prefix("dm-")
            .is_some_and(|s| s.parse::<u32>().is_ok()),
        _ => false,
    };
    let full = size > 0 && size == num("sectors")?;
    let single = num("single_btrfs_device_match")? == 1;
    let direct = equal && btrfs && single && origin && full && num("driver")? == 1;
    let mut flags = vec![];
    for label in [
        "latemount",
        "check",
        "resize",
        "formattable",
        "fscompress",
        "quota",
        "checkpoint_fs",
        "inlinecrypt",
        "fileencryption",
        "metadata_encryption",
        "explicit_subvolume",
    ] {
        if items.get(format!("option_{label}").as_str()) == Some(&"1") {
            flags.push(label);
        }
    }
    let mut blocked = vec![];
    if !equal {
        blocked.push("system views disagree");
    }
    if !btrfs {
        blocked.push("system /data is not a writable direct Btrfs root");
    }
    if !origin || !full || !single {
        blocked.push("full userdata not established as the sole Btrfs device");
    }
    if num("btrfs_records")? != 1 || num("entries")? != 1 || num("userdata_records")? != 1 {
        blocked.push("no exclusive Btrfs userdata entry in active vendor fstab");
    }
    if flags.contains(&"formattable") {
        blocked.push("failure path may format the disk");
    }
    Ok(
        json!({"schema":1,"model":get("model")?,"rom":get("build")?,"kernel":get("kernel")?,
      "btrfs_registered":num("driver")?==1,"system_views":views,"views_agree":equal,"boot_complete":true,
      "physical_node":physical,"bytes":size.checked_mul(512).ok_or_else(||Error::other("oversized geometry"))?,
      "logical_sector":num("physical_sector_size")?,"source_type":transport,"source_covers_partition":origin&&full,
      "btrfs_single_device_match":single,"direct_data_observed":direct,
      "fstab":{"path":"/vendor/etc/fstab.qcom","total_data_entries":num("entries")?,
        "btrfs":num("btrfs_records")?,"f2fs":num("f2fs_records")?,"flags":flags},
      "boot":{"vendor_late_line":num("vendor_late_line")?,"policy_init_line":num("policy_init_line")?,
        "init_user0_line":num("user0_line")?,"required_directories":num("required_directories")?,
        "conditional_directories":num("conditional_directories")?,"casefold_property":get("casefold")?},
      "issues":blocked, "scope":"observations only; never authorizes erase or replacement"}),
    )
}
fn run() -> Result<bool> {
    let args: Vec<_> = env::args().skip(1).collect();
    let [serial] = args.as_slice() else {
        return Err(Error::other("system_data AUTHORIZED_SERIAL"));
    };
    require(
        !serial.is_empty() && !serial.starts_with('-') && !serial.contains(char::is_whitespace),
        "invalid serial",
    )?;
    let result = Command::new("adb")
        .args(["-s", serial, "shell", "-T", COLLECT])
        .output()?;
    require(
        result.status.success() && result.stdout.len() < 16384,
        "target not confirmed or system mount information unavailable",
    )?;
    let data =
        assemble(&String::from_utf8(result.stdout).map_err(|_| Error::other("invalid response"))?)?;
    println!("{}", serde_json::to_string_pretty(&data)?);
    Ok(data["direct_data_observed"] == true)
}
fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(2),
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    // Text-only parser inputs. No devices, test filesystems or mount calls.
    const TEXT: &str = "model=RMX3701\nbuild=rom\nkernel=5.10\ncomplete=1\nfinal=1\nstart=10\nend=10\ndriver=1\nphysical=sda14\nphysical_sectors=123\nphysical_sector_size=4096\nsectors=123\ndirect_slave=userdata_mapper\nsingle_btrfs_device_match=1\nentries=1\nbtrfs_records=1\nf2fs_records=0\nuserdata_records=1\ncasefold=1\nvendor_late_line=136\npolicy_init_line=1252\nuser0_line=1653\nrequired_directories=30\nconditional_directories=4\n";
    fn samples() -> String {
        let mut s = TEXT.to_string();
        for p in WATCH {
            s.push_str(&format!("{p}=0:41 /@userdata btrfs dm-20 rw 9123683e\n"));
        }
        s
    }
    #[test]
    fn only_whole_real_device_passes() {
        let data = samples();
        assert_eq!(assemble(&data).unwrap()["direct_data_observed"], true);
        for (a, b) in [
            ("dm-20", "loop7"),
            (" /@userdata ", " other-root "),
            (" rw ", " ro "),
            ("9123683e", "f2f52010"),
            (" btrfs ", " f2fs "),
            ("single_btrfs_device_match=1", "single_btrfs_device_match=0"),
            ("direct_slave=userdata_mapper", "direct_slave=other"),
            ("vold=0:41", "vold=0:99"),
            ("\nsectors=123", "\nsectors=100"),
        ] {
            assert_eq!(
                assemble(&data.replace(a, b)).unwrap()["direct_data_observed"],
                false,
                "{a}"
            );
        }
        for (a, b) in [
            ("vold=", "other="),
            ("final=1", "final=0"),
            ("end=10", "end=11"),
        ] {
            assert!(assemble(&data.replace(a, b)).is_err());
        }
    }
}
