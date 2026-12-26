#!/usr/bin/env python3
"""Render the checked-in measurements to an offline page. Requires markdown-it-py."""
import base64, json, re, sys
from pathlib import Path
from markdown_it import MarkdownIt

root = Path(__file__).resolve().parent.parent
data = root / "evidence"
site = "https://github.com/csbxd/Canopy-Btrfs"
def read(name):
    return json.loads((data / name).read_text(encoding="utf-8"))

def link(match):
    path = (root/"docs"/match.group(1)).resolve().relative_to(root)
    return "]("+site+("/tree/main/" if (root/path).is_dir() else "/blob/main/")+str(path)+")"

def article():
    raw = (root/"docs/userdata.md").read_text(encoding="utf-8")
    raw = re.sub(r"\]\((\.\./[^)]+)\)",link,raw)
    raw = raw[raw.index("## RMX3701"):]
    content = MarkdownIt("commonmark",{"html":False}).enable("table").render(raw)
    return content.replace("<table>",'<div class="overflow"><table>').replace("</table>","</table></div>")

def record(ref):
    q = read("qemu/"+ref+".json")
    l = read("layer/"+ref+".json") if (data/"layer"/(ref+".json")).is_file() else None
    b = read("build/"+ref+".json") if (data/"build"/(ref+".json")).is_file() else {}
    if l is not None:
        assert q["kernel"]==l["kernel"] and q["page_size"]==l["page_size"]
    dm = read("metadata/"+ref+"-layer.json") if (data/"metadata"/(ref+"-layer.json")).is_file() else None
    if dm is not None:
        assert dm["dm_default_key_tested"] and dm["new_and_old_versions_verified"]
    geometry = read("geometry/"+ref+".json") if (data/"geometry"/(ref+".json")).is_file() else None
    return {"ref":ref,"direct":q,"layer":l,"build":b,"metadata":dm,"geometry":geometry}

def main():
    items = [record(p.stem) for p in sorted((data/"qemu").glob("*.json")) if p.stem.startswith("android")]
    items.sort(key=lambda x:(x["ref"].startswith("android-mainline"),x["ref"][:9],x["direct"]["page_size"],x["ref"]))
    experiments = [read("experimental/"+name+".json") for name in ("upstream-v7","ack17","next","ack17-api")
                   if (data/"experimental"/(name+".json")).is_file()]
    android = {p.stem.removeprefix("avd36-"):read("android/"+p.name)
               for p in sorted((data/"android").glob("avd36-*.json"))}
    for name in ("ext4", "btrfs", "f2fs"):
        if name in android:
            boots = android[name]["runs"]
            assert [row["name"] for row in boots]==["first","update","current","restored","final"]
            assert all(row["clean_shutdown"] and row["fs"]==name and row["init_user0"] for row in boots)
            assert boots[0]["after_sha256"] == boots[3]["before_sha256"] != boots[4]["before_sha256"]
    app = read("device/rmx3701-app-v3.json")
    choices = {
        "btrfs": [
            ("roundtrip", "跨内核 · 6.6 → 6.12 → 6.18 → 6.6 → 6.18"),
            ("ack15-app", "6.6.165 · Android 15 ACK"),
            ("ack16-app", "6.12.122 · Android 16 ACK"),
            ("desktop-app-v3", "6.18.39 · Android 17 ACK"),
        ],
        "f2fs": [
            ("android12-5.10-f2fs-app", "5.10.276 · Android 12 ACK · 应用恢复"),
            ("android12-5.10-f2fs", "5.10.276 · Android 12 ACK"),
            ("android13-5.10-f2fs", "5.10.276 · Android 13 ACK"),
            ("android13-5.15-f2fs", "5.15.227 · Android 13 ACK"),
            ("android14-5.15-f2fs", "5.15.227 · Android 14 ACK"),
            ("android14-6.1-f2fs", "6.1.195 · Android 14 ACK"),
            ("ack15-f2fs", "6.6.165 · Android 15 ACK"),
            ("ack16-f2fs", "6.12.122 · Android 16 ACK"),
            ("desktop-f2fs-v2", "6.18.39 · Android 17 ACK"),
        ],
        "wal": [("sqlite-wal", "6.18.39 · SQLite 3.44.3")],
        "users": [
            ("users-btrfs", "6.18.39 · 原生 Btrfs"),
            ("ack16-users", "6.12.122 · 原生 Btrfs"),
            ("ack15-users", "6.6.165 · 原生 Btrfs"),
            ("users-f2fs", "6.18.39 · 分层 F2FS"),
        ],
    }
    for mode, options in choices.items():
        for file, _label in options:
            result = read("android/"+file+".json")
            native = result["host_snapshot"] is False
            boots = result["runs"]
            assert result["full_android_boot_required"] and result["virtual_device"]
            assert not result["hardware_wrapped_key_tested"] and not result["physical_hardware_tested"]
            assert not result["metadata_in_snapshot"] and len(boots) == 5
            assert all(r["framework"]["user0"] == "RUNNING_UNLOCKED" and r["clean_shutdown"] and
                       r["boot_completed_observed"] and r["ce_available_observed"] and
                       r["selinux_enforcing"] and r["fbe"] and r["metadata_encryption"] and
                       r["fs"] == ("btrfs" if native else "f2fs") for r in boots)
            if mode == "wal":
                assert boots[0]["wal"]["wal_sha256"] == boots[3]["wal"]["wal_sha256"]
                assert [r["wal"]["generation_after"] for r in boots] == [1,2,2,3,2]
            if mode == "users":
                assert all(r["background_user"]["verified_de_and_ce"] and
                           r["background_user"]["stopped_and_restarted"] for r in boots)
            if mode == "btrfs" or file.endswith("-f2fs-app"):
                records = [(r["native_btrfs"] if native else r)["app"] for r in boots]
                assert all(r["apk_sha256"] == app["apk_sha256"] for r in records)
                for previous, following in ((0,1),(1,2),(0,3),(2,4)):
                    assert records[previous]["private_after_sha256"] == records[following]["private_before_sha256"]
            android[file] = result
    for i, key in enumerate(("ack15-app","ack16-app","desktop-app-v3","ack15-app","desktop-app-v3")):
        assert android["roundtrip"]["runs"][i]["kernel_sha256"] == android[key]["kernel_sha256"]
    writes = [read("android/"+file+".json") for file in ("ack15-repeated","ack16-repeated","repeated-writes")]
    assert len({r["kernel_image_sha256"] for r in writes})==3
    assert all(r["boots"] == 32 and r["vcpus"] == 4 for r in writes)
    v4 = read("device/rmx3701-app-v4.json")
    geometry = read("geometry/desktop-16k.json")
    assert all(boot["app"]["apk_sha256"] == app["apk_sha256"] for boot in geometry["runs"])
    continuity = {k: read("continuity/"+k+".json") for k in ("nine-ack","5.4","5.10")}
    receivers = read("continuity/receive.json")["results"]
    assert len(receivers) == 9
    for suite in continuity.values():
        assert len(suite["runs"]) == 12 and not suite["android_framework"]
        assert all(r["offline_check"] and r["snapshot_kept"] and r["snapshot_readonly"] for r in suite["runs"])
        assert sum(r["qemu_interrupted"] for r in suite["runs"]) == 4
    for target in receivers:
        matched = [r for r in continuity["nine-ack"]["runs"] if r["branch"] == target["branch"]]
        assert matched and all(r["image_sha256"] == target["kernel_sha256"] for r in matched)
        for row in target["runs"]:
            assert row["contents_verified"] and row["original_names_restored"] and row["offline_check"]
            files = v4["private_fixture"]["streams"]
            assert row["full_stream_bytes"] == files[f"v{row['version']}-full"]["bytes"]
            assert row["incremental_stream_bytes"] == files[f"v{row['version']}-delta"]["bytes"]
    health=read("volume-health.json")
    assert len(health)==len(items)
    assert {h["branch"] for h in health}=={i["ref"] for i in items}
    obj={"release":v4,"pageTrial":geometry,"receivers":receivers,"continuity":continuity,
         "android":android,"choices":choices,"writes":writes,"health":health,"app":app,"cases":items,"experiment":experiments,"phone":read("device/rmx3701.json"),
         "corpus":read("device/compression.json"),"refs":json.loads((root/"tools/refs.json").read_text())}
    payload = json.dumps(obj,ensure_ascii=False,separators=(",",":")).replace("<","\\u003c")
    result = (root/"docs/template.html").read_text(encoding="utf-8").replace("@@ARTICLE@@",article())
    result = result.replace("@@EVIDENCE@@",payload)
    for name in ("overview","pair","snapshots"):
        encoded = base64.b64encode((root/"docs/screens"/(name+".png")).read_bytes()).decode()
        result = result.replace("@@"+name.upper()+"@@","data:image/png;base64,"+encoded)
    assert "@@" not in result
    dest = Path(sys.argv[1]) if len(sys.argv)>1 else Path("build/Canopy-report.html")
    dest.parent.mkdir(parents=True,exist_ok=True)
    dest.write_text(result,encoding="utf-8")
    print(f"{len(items)} ACK runs, {len(experiments)} experimental kernels, {dest}")

if __name__ == "__main__":
    main()
