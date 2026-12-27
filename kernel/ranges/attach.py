#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Upgrade ONLY the exact, already copied kernel/dual observation source."""
from pathlib import Path
from hashlib import sha256
import sys

if len(sys.argv)!=2:
    raise SystemExit("attach.py WORKING_COMMON_COPY")
here=Path(__file__).resolve().parent
base=Path(sys.argv[1]).resolve(strict=True)
core=base/"block/partitions/core.c"
super_c=base/"fs/f2fs/super.c"
if (sha256(core.read_bytes()).hexdigest()!="1c64e08ca6c0626a9e86f2c83d85bdeee054cc43a72f55ba9bc037d55e6a146f"
    or sha256(super_c.read_bytes()).hexdigest()!="9b4bd17a16db57ac7bdc0315c4f709c66a3b8efdb62597c6534e230cd18763c5"):
    raise SystemExit("Only an exact unmodified observation build is supported")
def replace(text,old,new):
    if text.count(old)!=1:
        raise SystemExit(f"Expected one occurrence of {old!r}")
    return text.replace(old,new)
a=replace(core.read_text(),'#include "canopy-block.h"','#include "canopy-gate.h"')
a=replace(a,'\tcanopy_inspect_ufs(disk, state);\n\n','')
a=replace(a,'\tpart = add_partition(disk, p, from, size, state->parts[p].flags,','''	if (p == 14) {
		size = canopy_limit(disk, state, size);
		if (!size)
			return true;
	}

	part = add_partition(disk, p, from, size, state->parts[p].flags,''')
a=replace(a,'\tif (IS_BUILTIN(CONFIG_BLK_DEV_MD) &&','''	if (p == 14 && size < state->parts[p].size &&
	    canopy_profile(disk, state)) {
		struct partition_meta_info pool = { .volname = "canopy_pool" };
		struct hd_struct *sibling;

		sibling = add_partition(disk, 15, from + size,
					state->parts[p].size - size,
					ADDPART_FLAG_NONE, &pool);
		if (IS_ERR(sibling))
			pr_err("canopy-capacity: pool unavailable %pe\\n", sibling);
	}

	if (IS_BUILTIN(CONFIG_BLK_DEV_MD) &&''')
b=replace(super_c.read_text(),'#include "canopy-f2fs.h"','#include "canopy-return.h"\n#include "canopy-telemetry.h"')
b=replace(b,'\tint recovery, i, valid_super_block;', '\tint recovery, i, valid_super_block;\n\tstruct canopy_return returned;')
b=replace(b,'\terr = f2fs_build_segment_manager(sbi);','\tcanopy_prepare_return(sbi, recovery, &returned);\n\terr = f2fs_build_segment_manager(sbi);')
b=replace(b,'\tcanopy_inspect_f2fs(sbi);','''	err = canopy_finish_return(sbi, &returned);
	if (err)
		goto free_sm;
	canopy_inspect_f2fs(sbi);''')
for f,h in [(core,"canopy-gate.h"),(super_c,"canopy-return.h"),(super_c,"canopy-telemetry.h")]:
    if f.is_symlink() or not f.resolve().is_relative_to(base):
        raise SystemExit("Untrusted working tree")
    with f.with_name(h).open("xb") as out:
        out.write((here/h).read_bytes())
core.write_text(a)
super_c.write_text(b)
