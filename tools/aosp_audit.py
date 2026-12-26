#!/usr/bin/env python3
"""Fetch and index selected files from pinned android16-release AOSP repos."""
from ack_audit import refs, cache, fetch, sha, out
import concurrent.futures,json,re
files={
    "platform/system/core":"fs_mgr/fs_mgr.cpp fs_mgr/fs_mgr_format.cpp fs_mgr/libfstab/fstab.cpp init/builtins.cpp init/first_stage_mount.cpp init/fscrypt_init_extensions.cpp rootdir/init.rc",
    "platform/system/vold":"Checkpoint.cpp EncryptInplace.cpp FsCrypt.cpp MetadataCrypt.cpp KeyStorage.cpp Utils.cpp VoldNativeService.cpp",
    "platform/system/extras":"libfscrypt/fscrypt.cpp",
    "platform/bootable/recovery":"recovery_utils/roots.cpp install/wipe_data.cpp",
    "platform/frameworks/native":"cmds/installd/InstalldNativeService.cpp cmds/installd/QuotaUtils.cpp cmds/installd/utils.cpp",
    "platform/system/sepolicy":"private/genfs_contexts private/fs_use public/file.te private/file_contexts",
}
def one(pair):
    repo,file=pair
    rev=refs[repo.replace("/","-")]
    link=f"https://android.googlesource.com/{repo}/+/{rev}/{file}"
    b=fetch(link+"?format=TEXT",cache/repo/file,True)
    text=b.decode()
    hits={}
    for i,line in enumerate(text.splitlines(),start=1):
        for m in re.finditer(r'\b(?:btrfs|f2fs|ext4|checkpoint_fs|checkpoint_blk|checkpoint=|fs_mgr_do_format|fs_mgr_do_mount|fs_mgr_mount_all|FS_IOC_\w+|FSCRYPT_\w+|PRJQUOTA|Q_GETQUOTA|FS_XFLAG_PROJINHERIT|FS_CASEFOLD_FL|FS_IOC_FSSETXATTR|fileencryption|formattable|fscrypt_policy_\w+|fscrypt_initialize_systemwide_keys|installKey|mountFstab|mount_with_retries|default-key|format_volume|encrypt_inplace|DoEncryptInPlace|fs_use_xattr|WipeData|enablefilecrypto|installkey|init_user0|mount_all|vdc|fsverity)\b',line,re.I):
            hits.setdefault(m.group().lower(),[]).append(i)
    return {"url":link,"sha256":sha(b),"lines":len(text.splitlines()),"matches":hits}
if __name__=="__main__":
    pairs=[(repo,file) for repo in files for file in files[repo].split()]
    with concurrent.futures.ThreadPoolExecutor(4) as pool:
        results=list(pool.map(one,pairs))
    records={repo+"/"+f:r for (repo,f),r in zip(pairs,results)}
    (out/"aosp-index.json").write_text(json.dumps(records,indent=2)+"\n")
    for f,r in records.items():
        print(f, r['lines'], r['matches'].get('btrfs',[]))
