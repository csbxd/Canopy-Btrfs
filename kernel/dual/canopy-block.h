/* SPDX-License-Identifier: GPL-2.0-only */
/* Built into block/partitions/core.c on the RMX3701 kernel.
 * Inspect the UFS geometry BEFORE publication. No changes to the parsed
 * entries, block devices or media. No raw sector or key reads.
 */
#include <linux/timekeeping.h>

static u64 canopy_scan_ns;

/* Internal, not exported to modules. */
u64 canopy_rmx3701_before_publication(void);
u64 canopy_rmx3701_before_publication(void)
{
	return READ_ONCE(canopy_scan_ns);
}

static void canopy_inspect_ufs(struct gendisk *disk,
			       const struct parsed_partitions *state)
{
	const sector_t unit = 1ULL << 21;
	const sector_t skip = 4056;
	const sector_t front = 1425791136;
	sector_t cursor;
	unsigned int i;
	u64 start;

	if (READ_ONCE(canopy_scan_ns) || strcmp(disk->disk_name, "sda") ||
	    disk->major != 8 || disk->first_minor || state->limit <= 14 ||
	    get_capacity(disk) != 1991671808 ||
	    bdev_logical_block_size(state->bdev) != 4096 ||
	    state->access_beyond_eod || !state->parts[14].has_info ||
	    strcmp(state->parts[14].info.volname, "userdata") ||
	    state->parts[14].from != 29005664 ||
	    state->parts[14].size != 1962666104)
		return;

	for (i = 1; i < state->limit; i++) {
		if (i != 14 && state->parts[i].size &&
		    (state->parts[i].from > state->parts[14].from ||
		     state->parts[i].size > state->parts[14].from -
					    state->parts[i].from))
			return;
	}

	cursor = state->parts[14].size - skip;
	for (i = 0; i < 256; i++) {
		if (cursor < unit || (state->parts[14].from + cursor) % 4096)
			return;
		cursor -= unit;
	}
	if (cursor != front)
		return;
	start = ktime_get_boottime_ns();
	WRITE_ONCE(canopy_scan_ns, start);
	pr_info("canopy-capacity: before-publish ns=%llu mode=observe sectors=%llu prefix=%llu chunks=256\n",
		start, (u64)state->parts[14].size, (u64)cursor);
}
