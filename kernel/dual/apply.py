#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Add the measurement-only hooks to a new copy of the pinned RMX3701 kernel."""
import hashlib
from pathlib import Path
import shutil
import sys

if len(sys.argv) != 3:
    raise SystemExit("apply.py ORIGINAL_COMMON NEW_COMMON")
here = Path(__file__).resolve().parent
base = Path(sys.argv[1]).resolve(strict=True)
out = Path(sys.argv[2]).resolve()
if out.exists() or out.is_relative_to(base):
    raise SystemExit("Use an empty destination outside the existing source tree")
edits = [
    ("block/partitions/core.c", "canopy-block.h",
     "2527cc27b71eb8047681512c19cd05231191dd9c158f9ddf7e2d6cc365359172",
     '#include "check.h"', '\t/* tell userspace that the media / partition table may have changed */',
     '\tcanopy_inspect_ufs(disk, state);'),
    ("fs/f2fs/super.c", "canopy-f2fs.h",
     "d41235f9564dd681bdd34f6b136c58718e3e41be5e0aad7d21a9c1bf7e69de9f",
     '#include "gc.h"', '\terr = f2fs_build_node_manager(sbi);', '\tcanopy_inspect_f2fs(sbi);'),
]
prepared = []
for file, header, digest, after, before, call in edits:
    target = base / file
    data = target.read_bytes()
    if hashlib.sha256(data).hexdigest() != digest or not target.resolve().is_relative_to(base):
        raise SystemExit(f"Unmatched source {file}")
    text = data.decode()
    if text.count(after) != 1 or text.count(before) != 1:
        raise SystemExit("Unmatched insertion point")
    text = text.replace(after, after+'\n#include "' + header + '"').replace(before, call+'\n\n'+before)
    prepared.append((file, header, text))
shutil.copytree(base, out, symlinks=True)
for file, header, text in prepared:
    dest = out / file
    if not dest.resolve().is_relative_to(out) or dest.is_symlink():
        raise SystemExit("Unexpected symlink")
    with (dest.parent / header).open("xb") as f:
        f.write((here / header).read_bytes())
    dest.write_text(text)
    print(file, hashlib.sha256(dest.read_bytes()).hexdigest())
