/* SPDX-License-Identifier: GPL-2.0-only */
/* Included by fs/f2fs/super.c, 5.10.276 built-in F2FS only.
 * Capture counters once, after SIT initialization and before the first
 * mount can return. No changes to filesystem configuration.
 */
#include <linux/timekeeping.h>
#include <linux/proc_fs.h>
#include <linux/seq_file.h>

extern u64 canopy_rmx3701_before_publication(void);

#define CANOPY_CAP_STEPS 903
static struct {
	u64 ufs_ns, mount_ns, elapsed;
	u32 flags, valid, budget, nonempty[CANOPY_CAP_STEPS + 1];
	u32 blocks[CANOPY_CAP_STEPS + 1];
	bool ready;
} canopy_capacity;
static DEFINE_MUTEX(canopy_capacity_lock);

static int canopy_capacity_show(struct seq_file *m, void *v)
{
	unsigned int i;

	if (!smp_load_acquire(&canopy_capacity.ready))
		return -ENODATA;
	seq_printf(m, "canopy-observe-v1 %llu %llu %llu %u %u %u\n",
		   canopy_capacity.ufs_ns, canopy_capacity.mount_ns,
		   canopy_capacity.elapsed, canopy_capacity.flags,
		   canopy_capacity.valid, canopy_capacity.budget);
	for (i = 0; i <= CANOPY_CAP_STEPS; i++)
		seq_printf(m, "%u %u %u\n", i, canopy_capacity.nonempty[i],
			   canopy_capacity.blocks[i]);
	return 0;
}

static void canopy_inspect_f2fs(struct f2fs_sb_info *sbi)
{
	const struct f2fs_super_block *s = F2FS_RAW_SUPER(sbi);
	unsigned int size = MAIN_SEGS(sbi), occupied = 0, valid = 0, k;
	u64 stamp = canopy_rmx3701_before_publication();

	if (!stamp || strncmp(sbi->sb->s_id, "dm-", 3) ||
	    i_size_read(sbi->sb->s_bdev->bd_inode) != 1004885045248LL ||
	    le64_to_cpu(s->block_count) != 245333263 ||
	    le32_to_cpu(s->segment0_blkaddr) != 512 ||
	    le32_to_cpu(s->main_blkaddr) != 542208 ||
	    sbi->blocks_per_seg != 512 || sbi->segs_per_sec != 1 ||
	    size != 478107 || MAIN_SECS(sbi) != size ||
	    sbi->user_block_count < sbi->total_valid_block_count ||
	    f2fs_is_multi_device(sbi))
		return;

	mutex_lock(&canopy_capacity_lock);
	if (canopy_capacity.ready)
		goto out;
	canopy_capacity.ufs_ns = stamp;
	canopy_capacity.mount_ns = ktime_get_boottime_ns();
	canopy_capacity.flags = le32_to_cpu(F2FS_CKPT(sbi)->ckpt_flags);
	canopy_capacity.valid = sbi->total_valid_block_count;
	canopy_capacity.budget = sbi->user_block_count -
				 sbi->total_valid_block_count;
	/* Include the extra section required by absolute alignment. */
	for (k = 1; k <= CANOPY_CAP_STEPS; k++) {
		unsigned int low = MAIN_SEGS(sbi) - (k * 512 + 1);

		while (size > low) {
			unsigned int n;

			--size;
			n = get_valid_blocks(sbi, size, false);
			occupied += !!n;
			valid += n;
		}
		canopy_capacity.nonempty[k] = occupied;
		canopy_capacity.blocks[k] = valid;
	}
	canopy_capacity.elapsed = ktime_get_boottime_ns() -
				  canopy_capacity.mount_ns;
	smp_store_release(&canopy_capacity.ready, true);
	if (!proc_create_single("canopy_capacity", 0400, NULL,
				canopy_capacity_show))
		pr_warn("canopy-capacity: diagnostic counters unavailable\n");
	pr_info("canopy-capacity: pre-mount ns=%llu mode=observe blocks=245333263 chunks=256 valid=%u elapsed_ns=%llu\n",
		canopy_capacity.mount_ns, canopy_capacity.blocks[256],
		canopy_capacity.elapsed);
out:
	mutex_unlock(&canopy_capacity_lock);
}
