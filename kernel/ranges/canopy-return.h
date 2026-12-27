/* SPDX-License-Identifier: GPL-2.0-only */
/* Paired return of whole, previously removed, EMPTY sections on a verified
 * 5.10.276 layout. Original SIT/NAT/SSA placement is mandatory. Never
 * changes a policy, a key, an extent or a file address. No generic growing.
 */
#include <linux/device-mapper.h>
#include <linux/dm-ioctl.h>
#include <linux/of.h>

extern u64 canopy_rmx3701_sizes(u32 *previous, u32 *active, bool *complete);

struct canopy_return {
	u32 old_main;
	u32 new_main;
};

static bool canopy_data_device(struct super_block *sb)
{
	struct mapped_device *md;
	char name[DM_NAME_LEN];
	int error;

	if (of_machine_is_compatible("linux,dummy-virt") &&
	    !strcmp(sb->s_id, "loop0p14"))
		return true;
	if (strncmp(sb->s_id, "dm-", 3))
		return false;
	md = dm_get_md(sb->s_bdev->bd_dev);
	if (!md)
		return false;
	error = dm_copy_name_and_uuid(md, name, NULL);
	dm_put(md);
	return !error && !strcmp(name, "userdata");
}

static bool canopy_header(const struct f2fs_super_block *s, u32 main)
{
	return le32_to_cpu(s->segment_count) == main + 1058 &&
		le32_to_cpu(s->segment_count_main) == main &&
		le32_to_cpu(s->section_count) == main &&
		le32_to_cpu(s->segment_count_ckpt) == 2 &&
		le32_to_cpu(s->segment_count_sit) == 36 &&
		le32_to_cpu(s->segment_count_nat) == 84 &&
		le32_to_cpu(s->segment_count_ssa) == 936 &&
		le32_to_cpu(s->segment0_blkaddr) == 512 &&
		le32_to_cpu(s->main_blkaddr) == 542208 &&
		le64_to_cpu(s->block_count) == 542208ULL + main * 512ULL + 271;
}

/* Before the segment arrays are allocated. Can only restore sections removed
 * by the kernel shrink path, up to the ORIGINAL mkfs geometry. This first
 * pass operates on the in-memory superblock only. The live checkpoint still
 * limits allocation to the old user block count.
 */
static void canopy_prepare_return(struct f2fs_sb_info *sbi, int recovery,
				  struct canopy_return *r)
{
	struct f2fs_super_block *s = F2FS_RAW_SUPER(sbi);
	struct f2fs_checkpoint *cp = F2FS_CKPT(sbi);
	u32 previous, active, from, to;
	u64 seq, budget;
	bool complete;

	r->old_main = r->new_main = 0;
	seq = canopy_rmx3701_sizes(&previous, &active, &complete);
	if (!seq || !complete || previous <= active || !active ||
	    previous > 883 || recovery || f2fs_readonly(sbi->sb) ||
	    bdev_read_only(sbi->sb->s_bdev) || f2fs_is_multi_device(sbi) ||
	    sbi->blocks_per_seg != 512 || sbi->segs_per_sec != 1 ||
	    sbi->secs_per_zone != 1 || test_opt(sbi, DISABLE_CHECKPOINT) ||
	    le32_to_cpu(cp->ckpt_flags) & (CP_DISABLED_FLAG | CP_ERROR_FLAG |
		CP_RESIZEFS_FLAG | CP_FSCK_FLAG | CP_QUOTA_NEED_FSCK_FLAG) ||
	    le32_to_cpu(cp->overprov_segment_count) != 722 ||
	    i_size_read(sbi->sb->s_bdev->bd_inode) !=
		(1962666104ULL - 4056 - active * 2097152ULL) * 512 ||
	    !canopy_data_device(sbi->sb))
		return;

	from = 478107 - previous * 512 - 1;
	to = 478107 - active * 512 - 1;
	budget = le64_to_cpu(cp->user_block_count);
	if (budget != (from - 722) * 512ULL ||
	    sbi->user_block_count != budget ||
	    (!canopy_header(s, from) && !canopy_header(s, to)))
		return;

	r->old_main = from;
	r->new_main = to;
	s->block_count = cpu_to_le64(542208ULL + to * 512ULL + 271);
	s->segment_count = cpu_to_le32(to + 1058);
	s->segment_count_main = cpu_to_le32(to);
	s->section_count = cpu_to_le32(to);
	sbi->total_sections = to;
}

/* Commit only after verifying the new segment maps. A reset before the
 * checkpoint still leaves a valid smaller allocation budget, recognized
 * by the previous test on the next boot. Use F2FS's own backup-first commit.
 */
static int canopy_finish_return(struct f2fs_sb_info *sbi,
				const struct canopy_return *r)
{
	u32 i;
	int error;

	if (!r->new_main)
		return 0;
	if (MAIN_SEGS(sbi) != r->new_main || is_sbi_flag_set(sbi, SBI_NEED_FSCK))
		return -EFSCORRUPTED;
	for (i = r->old_main; i < r->new_main; ++i) {
		if (get_valid_blocks(sbi, i, false))
			return -EFSCORRUPTED;
	}

	error = f2fs_commit_super(sbi, false);
	if (error)
		return error;
	sbi->user_block_count = (r->new_main - 722) * 512U;
	F2FS_CKPT(sbi)->user_block_count = cpu_to_le64(sbi->user_block_count);
	set_sbi_flag(sbi, SBI_IS_DIRTY);
	pr_info("canopy-capacity: returned sections=%u main=%u\n",
		r->new_main - r->old_main, r->new_main);
	return 0;
}
