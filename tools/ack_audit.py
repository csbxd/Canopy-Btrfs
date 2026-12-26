#!/usr/bin/env python3
"""Reproduce the arm64 ACK source audit. Public, pinned Gitiles objects only."""
import base64, concurrent.futures, hashlib, io, json, re, subprocess, sys, tarfile
from pathlib import Path
root=Path(__file__).resolve().parent
refs=json.loads((root/"refs.json").read_text())
cache=Path(sys.argv[1] if len(sys.argv)>1 else "audit-cache")
out=Path(sys.argv[2] if len(sys.argv)>2 else "audit-results")
out.mkdir(parents=True,exist_ok=True)
cache.mkdir(parents=True,exist_ok=True)
def fetch(url,path,decode=False):
    if path.exists():
        return path.read_bytes()
    data=subprocess.check_output(["curl","--fail","--silent","--show-error","--retry","3","--retry-all-errors",
                                  "--connect-timeout","15","--max-time","150",url])
    if decode: data=base64.b64decode(data,validate=True)
    if not data: raise ValueError(url)
    path.parent.mkdir(parents=True,exist_ok=True)
    path.write_bytes(data)
    return data
def sha(data): return hashlib.sha256(data).hexdigest()
def audit(branch):
    commit=refs[branch]
    path=cache/commit
    base="https://android.googlesource.com/kernel/common/+"
    def get(f):
        return fetch(f"{base}/{commit}/{f}?format=TEXT",path/f,True)
    make=get("Makefile").decode()
    ver=".".join(re.search(r"^"+key+r"\s*=\s*(\d+)",make,re.M).group(1)
                 for key in ["VERSION","PATCHLEVEL","SUBLEVEL"])
    config=get("arch/arm64/configs/gki_defconfig").decode()
    keys="BTRFS_FS F2FS_FS EXT4_FS FS_ENCRYPTION FS_ENCRYPTION_INLINE_CRYPT FS_VERITY DM_DEFAULT_KEY".split()
    def lookup(k):
        m=re.search(r"^CONFIG_"+k+r"=(.+)$",config,re.M)
        return m.group(1) if m else ("n" if "# CONFIG_"+k+" is not set" in config else "absent")
    opt={k:lookup(k) for k in keys}
    archive=fetch(f"{base}archive/{commit}/fs/btrfs.tar.gz",path/"btrfs.tar.gz")
    sources={}
    with tarfile.open(fileobj=io.BytesIO(archive),mode="r:gz") as t:
        for e in t:
            if e.isfile() and (e.name.endswith((".c",".h")) or e.name in ("Kconfig","Makefile")):
                sources[e.name]=t.extractfile(e).read().decode(errors="replace")
    assert {"super.c","Kconfig","ioctl.c","Makefile","props.c"} <= sources.keys()
    patterns={"snap":r"case BTRFS_IOC_SNAP_CREATE_V2:", "info":r"case BTRFS_IOC_GET_SUBVOL_INFO:",
              "destroy_id":r"case BTRFS_IOC_SNAP_DESTROY_V2:", "zstd":r"BTRFS_COMPRESS_ZSTD",
              "compression_property":r"XATTR_BTRFS_PREFIX\s+\"compression\"",
              "verity":r"\b(?:s_vop|fsverity_operations|CONFIG_FS_VERITY)\b",
              "fscrypt_names":r"\b(?:fscrypt_str|fscrypt_setup_filename|fscrypt_name)\b",
              "fscrypt":r"\b(?:s_cop|fscrypt_operations|fscrypt_set_ops|fscrypt_encrypt_block_inplace|fscrypt_prepare_new_inode|fscrypt_set_context|FS_IOC_SET_ENCRYPTION_POLICY)\b",
              "project_quota":r"\b(?:PRJQUOTA|dquot_operations|s_qcop|FS_XFLAG_PROJINHERIT)\b",
              "casefold":r"\b(?:IS_CASEFOLDED|FS_CASEFOLD_FL|generic_ci_d_compare|utf8_casefold)\b"}
    found={}
    for key,regex in patterns.items():
        pat=re.compile(regex)
        hits=[]
        for f in sorted(sources):
            for m in pat.finditer(sources[f]):
                hits.append(f"{f}:{1+sources[f].count(chr(10),0,m.start())}")
        found[key]={"count":len(hits),"anchors":hits[:6]}
    result={"branch":branch,"commit":commit,"version":ver,"arm64_gki_defconfig":opt,
            "config_sha256":sha(config.encode()),"source_files":len(sources),
            "source_sha256":sha(b"".join(k.encode()+b"\0"+sources[k].encode()+b"\0" for k in sorted(sources))),
            "btrfs_matches":found}
    (path/"summary.json").write_text(json.dumps(result,indent=2)+"\n")
    print(branch,ver,opt['BTRFS_FS'],{k:v['count'] for k,v in found.items()},flush=True)
    return result
def main():
    branches=[k for k in refs if k.startswith("android")]
    with concurrent.futures.ThreadPoolExecutor(4) as pool:
        rows=list(pool.map(audit,branches))
    rows.sort(key=lambda x:int(x["branch"][7:9]) if x["branch"][7:9].isdigit() else 99)
    (out/"ack-audit.json").write_text(json.dumps(rows,indent=2)+"\n")
    table=["# ARM64 GKI 源码核对表","",
           "每行链接锁定到本次核对的提交。配置列只表示 gki_defconfig 是否显式选择该选项，不推断所有 OEM 最终配置。其余列表示在 fs/btrfs 源码中找到相应实现标记，不能替代编译和实测。详见同目录 JSON 的匹配数量、文件与行号。","",
           "| ACK | 版本 | BTRFS_FS | 快照 v2 | 按 ID 删除 | Zstd | fs-verity | 文件名辅助函数 | fscrypt 注册或策略 | 项目配额接口 | casefold |",
           "|---|---|---|---|---|---|---|---|---|---|---|"]
    for r in rows:
        url="https://android.googlesource.com/kernel/common/+/"+r['commit']+"/"
        config=r['arm64_gki_defconfig']['BTRFS_FS']
        cols=[f"[{r['branch']}]({url}fs/btrfs/)",r['version'],f"[{config}]({url}arch/arm64/configs/gki_defconfig)"]
        for k in ["snap","destroy_id","zstd","verity","fscrypt_names","fscrypt","project_quota","casefold"]:
            m=r['btrfs_matches'][k]
            cols.append("未见" if not m["count"] else "[有]("+url+"fs/btrfs/"+m["anchors"][0].replace(":","#")+")")
        table.append("| "+" | ".join(cols)+" |")
    (out/"ACK.md").write_text("\n".join(table)+"\n")
if __name__=="__main__": main()
