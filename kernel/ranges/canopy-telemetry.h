/* SPDX-License-Identifier: GPL-2.0-only */
/* Included by fs/f2fs/super.c, 5.10.276 built-in F2FS only.
 * Capture counters once, after SIT initialization and before the first
 * mount can return. No changes to filesystem configuration.
 */
#include <linux/timekeeping.h>
#include <linux/proc_fs.h>
#include <linux/seq_file.h>

extern u64 canopy_rmx3701_before_publication(void);
extern u64 canopy_rmx3701_sizes(u32 *previous, u32 *active, bool *complete);

#define CANOPY_CAP_STEPS 903
static struct {
	u64 ufs_ns, mount_ns, elapsed, seq;
	u32 old, active, unanimous;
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
	seq_printf(m, "canopy-dual-v1 %llu %llu %llu %u %u %u %llu %u %u %u\n",
		   canopy_capacity.ufs_ns, canopy_capacity.mount_ns,
		   canopy_capacity.elapsed, canopy_capacity.flags,
		   canopy_capacity.valid, canopy_capacity.budget, canopy_capacity.seq,
		   canopy_capacity.old, canopy_capacity.active, canopy_capacity.unanimous);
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

	u32 old, active;
	bool complete;
	u64 seq = canopy_rmx3701_sizes(&old, &active, &complete);
	u32 removed;

	if (active > 883)
		return;
	removed = active ? active * 512 + 1 : 0;
	if (!stamp || !canopy_data_device(sbi->sb) ||
	    i_size_read(sbi->sb->s_bdev->bd_inode) !=
		1004885045248LL - active * 1073741824ULL - (active ? 2076672 : 0) ||
	    le64_to_cpu(s->block_count) != 245333263ULL - removed * 512ULL ||
	    le32_to_cpu(s->segment0_blkaddr) != 512 ||
	    le32_to_cpu(s->main_blkaddr) != 542208 ||
	    sbi->blocks_per_seg != 512 || sbi->segs_per_sec != 1 ||
	    size != 478107 - removed || MAIN_SECS(sbi) != size ||
	    sbi->user_block_count < sbi->total_valid_block_count ||
	    f2fs_is_multi_device(sbi))
		return;

	mutex_lock(&canopy_capacity_lock);
	if (canopy_capacity.ready)
		goto out;
	canopy_capacity.ufs_ns = stamp;
	canopy_capacity.seq = seq;
	canopy_capacity.old = old;
	canopy_capacity.active = active;
	canopy_capacity.unanimous = complete;
	canopy_capacity.mount_ns = ktime_get_boottime_ns();
	canopy_capacity.flags = le32_to_cpu(F2FS_CKPT(sbi)->ckpt_flags);
	canopy_capacity.valid = sbi->total_valid_block_count;
	canopy_capacity.budget = sbi->user_block_count -
				 sbi->total_valid_block_count;
	/* Include the extra section required by absolute alignment. */
	for (k = active + 1; k <= CANOPY_CAP_STEPS; k++) {
		unsigned int low = 478107 - (k * 512 + 1);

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
	pr_info("canopy-capacity: pre-mount ns=%llu seq=%llu blocks=%llu chunks=%u valid256=%u elapsed_ns=%llu\n",
		canopy_capacity.mount_ns, seq, le64_to_cpu(s->block_count), active,
		canopy_capacity.blocks[256],
		canopy_capacity.elapsed);
out:
	mutex_unlock(&canopy_capacity_lock);
}
