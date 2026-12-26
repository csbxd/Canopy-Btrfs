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
    for key, profile in {"btrfs":"desktop-app-v3","f2fs":"desktop-f2fs-v2",
                          "users":"users-btrfs","userControl":"users-f2fs"}.items():
        result=read("android/"+profile+".json")
        assert len(result["runs"])==5 and result["full_android_boot_required"]
        assert all(r["framework"]["user0"]=="RUNNING_UNLOCKED" and r["clean_shutdown"] and
                   r["boot_completed_observed"] and r["ce_available_observed"] for r in result["runs"])
        android[key]=result
    health=read("volume-health.json")
    assert len(health)==len(items)
    assert {h["branch"] for h in health}=={i["ref"] for i in items}
    app=read("device/rmx3701-app-v3.json")
    assert all(r["native_btrfs"]["app"]["apk_sha256"]==app["apk_sha256"] for r in android["btrfs"]["runs"])
    obj={"android":android,"health":health,"app":app,"cases":items,"experiment":experiments,"phone":read("device/rmx3701.json"),
         "corpus":read("device/compression.json"),"refs":json.loads((root/"tools/refs.json").read_text())}
    payload = json.dumps(obj,ensure_ascii=False,separators=(",",":")).replace("<","\\u003c")
    result = (root/"docs/template.html").read_text(encoding="utf-8").replace("@@ARTICLE@@",article())
    result = result.replace("@@EVIDENCE@@",payload)
    for name in ("overview","compare","snapshots"):
        encoded = base64.b64encode((root/"docs/screens"/(name+".png")).read_bytes()).decode()
        result = result.replace("@@"+name.upper()+"@@","data:image/png;base64,"+encoded)
    assert "@@" not in result
    dest = Path(sys.argv[1]) if len(sys.argv)>1 else Path("build/Canopy-report.html")
    dest.parent.mkdir(parents=True,exist_ok=True)
    dest.write_text(result,encoding="utf-8")
    print(f"{len(items)} ACK runs, {len(experiments)} experimental kernels, {dest}")

if __name__ == "__main__":
    main()
