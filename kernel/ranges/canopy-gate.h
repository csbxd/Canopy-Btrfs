/* SPDX-License-Identifier: GPL-2.0-only */
/* Linux 5.10 built-in UFS view selection. No GPT writes. The views are
 * published only after reading the three records within the original tail.
 * Does not touch the parsed partition table, Android DM targets or keys.
 */
#include <linux/crc32.h>
#include <linux/of.h>
#include <linux/timekeeping.h>
#include <asm/unaligned.h>

#define CANOPY_START 29005664ULL
#define CANOPY_LENGTH 1962666104ULL
#define CANOPY_STEP 2097152ULL
#define CANOPY_SLACK 4056ULL
#define CANOPY_TOP 883U

struct canopy_view {
	u64 seq;
	u32 old, chunks;
	bool unanimous;
};

static struct canopy_view canopy_live;
static u64 canopy_scan_ns;

u64 canopy_rmx3701_before_publication(void);
u64 canopy_rmx3701_before_publication(void)
{
	return READ_ONCE(canopy_scan_ns);
}

u64 canopy_rmx3701_sizes(u32 *previous, u32 *active, bool *complete);
u64 canopy_rmx3701_sizes(u32 *previous, u32 *active, bool *complete)
{
	*previous = READ_ONCE(canopy_live.old);
	*active = READ_ONCE(canopy_live.chunks);
	*complete = READ_ONCE(canopy_live.unanimous);
	return READ_ONCE(canopy_live.seq);
}

static bool canopy_profile(struct gendisk *disk,
			   const struct parsed_partitions *state)
{
	unsigned int i;

	if (strcmp(disk->disk_name, "sda") || disk->major != 8 ||
	    disk->first_minor) {
		/* Only the QEMU virt board can exercise the synthetic fixture. */
		if (!of_machine_is_compatible("linux,dummy-virt") ||
		    strcmp(disk->disk_name, "loop0") || disk->major != 7)
			return false;
	}
	if (state->limit <= 15 || get_capacity(disk) != 1991671808 ||
	    bdev_logical_block_size(state->bdev) != 4096 ||
	    !state->parts[14].has_info ||
	    strcmp(state->parts[14].info.volname, "userdata") ||
	    state->parts[14].from != CANOPY_START ||
	    state->parts[14].size != CANOPY_LENGTH ||
	    state->parts[15].size)
		return false;
	for (i = 1; i < state->limit; ++i) {
		if (i != 14 && state->parts[i].size &&
		    (state->parts[i].from > CANOPY_START ||
		     state->parts[i].size > CANOPY_START - state->parts[i].from))
			return false;
	}
	return true;
}

static bool canopy_record(const u8 *p, struct canopy_view *v)
{
	u64 seq = get_unaligned_le64(p + 16);
	u32 old = get_unaligned_le32(p + 40);
	u32 n = get_unaligned_le32(p + 44);

	if (get_unaligned_le32(p + 56) != 1 ||
	    get_unaligned_le32(p + 60) != ~crc32_le(~0U, p, 60) ||
	    get_unaligned_le64(p + 24) != CANOPY_START ||
	    get_unaligned_le64(p + 32) != CANOPY_LENGTH ||
	    !seq || !n || n > CANOPY_TOP || old > CANOPY_TOP ||
	    (seq == 1 ? (old || n != 256) : !old) ||
	    get_unaligned_le64(p + 48) != CANOPY_LENGTH -
		CANOPY_SLACK - CANOPY_STEP * n)
		return false;
	v->seq = seq;
	v->old = old;
	v->chunks = n;
	return true;
}

static bool canopy_same(const struct canopy_view *a,
			const struct canopy_view *b)
{
	return a->seq == b->seq && a->old == b->old && a->chunks == b->chunks;
}

/* Only the view of userdata can be withheld. All other devices are
 * unchanged, including when the candidate records cannot be trusted.
 */
static int canopy_vote(struct parsed_partitions *state, struct canopy_view *out)
{
	const unsigned int back[] = { 512, 2048, 3584 };
	struct canopy_view votes[3] = { };
	unsigned int i, j, count = 0, seen = 0;

	for (i = 0; i < ARRAY_SIZE(back); i++) {
		Sector s;
		const u8 *buf = read_part_sector(state, CANOPY_START +
				CANOPY_LENGTH - back[i], &s);

		if (!buf)
			return -EIO;
		if (!memcmp(buf, "CanopyDualRMX01!", 16)) {
			seen++;
			if (canopy_record(buf, &votes[count]))
				count++;
		}
		put_dev_sector(s);
	}
	if (!seen)
		return 0;
	for (i = 0; i < count; ++i) {
		unsigned int same = 0;

		for (j = 0; j < count; ++j)
			same += canopy_same(&votes[i], &votes[j]);
		if (same > 1 || (count == 1 && votes[i].seq == 1)) {
			*out = votes[i];
			out->unanimous = same == 3;
			return 1;
		}
	}
	return -EUCLEAN;
}

/* Caller is in blk_add_partition immediately before add_partition.
 * No synthetic node if a marker is absent. Return the shortened length,
 * or zero to prevent using either range on a record conflict.
 */
static sector_t canopy_limit(struct gendisk *disk,
			     struct parsed_partitions *state, sector_t size)
{
	struct canopy_view selected = { };
	int rc;
	u64 start;

	if (!canopy_profile(disk, state))
		return size;
	rc = canopy_vote(state, &selected);
	if (rc < 0 || state->access_beyond_eod || size != CANOPY_LENGTH) {
		pr_err("canopy-capacity: unreadable or inconsistent boundary, withholding userdata\n");
		return 0;
	}
	if (rc)
		size -= CANOPY_SLACK + CANOPY_STEP * selected.chunks;
	start = ktime_get_boottime_ns();
	WRITE_ONCE(canopy_live.old, selected.old);
	WRITE_ONCE(canopy_live.chunks, selected.chunks);
	WRITE_ONCE(canopy_live.unanimous, selected.unanimous);
	WRITE_ONCE(canopy_live.seq, selected.seq);
	WRITE_ONCE(canopy_scan_ns, start);
	pr_info("canopy-capacity: before-publish ns=%llu seq=%llu previous=%u chunks=%u prefix=%llu complete=%u\n",
		start, selected.seq, selected.old, selected.chunks, (u64)size,
		selected.unanimous);
	return size;
}
