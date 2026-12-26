// SPDX-License-Identifier: GPL-2.0-only
// Thin C ABI for the installed LKL headers. One private disk, one process.
#include <lkl_host.h>
#include <stddef.h>
#include <time.h>

static int disk_id;
static struct lkl_disk disk;

int canopy_mount(int fd, char *path, size_t len) {
    lkl_host_ops.print = NULL;
    disk.fd = fd;
    int rc = lkl_init(&lkl_host_ops);
    if (rc < 0) return rc;
    disk_id = lkl_disk_add(&disk);
    if (disk_id < 0) {
        lkl_cleanup();
        return disk_id;
    }
    rc = lkl_start_kernel("mem=96M loglevel=1");
    if (rc < 0) {
        lkl_cleanup();
        return rc;
    }
    // Set the guest clock only. Otherwise file timestamps start at host uptime.
    struct timespec now;
    if (clock_gettime(CLOCK_REALTIME, &now) == 0) {
        const struct __lkl__kernel_timespec stamp = { now.tv_sec, now.tv_nsec };
        lkl_sys_clock_settime(0, &stamp);
    }
    rc = lkl_mount_dev(disk_id, 0, "btrfs",
                       LKL_MS_NOATIME | LKL_MS_NOSUID | LKL_MS_NODEV | LKL_MS_NOEXEC,
                       "subvolid=5", path, len);
    if (rc < 0) {
        lkl_sys_halt();
        lkl_cleanup();
    }
    return rc;
}

int canopy_unmount(void) {
    int rc = lkl_umount_dev(disk_id, 0, 0, 5000);
    lkl_sys_halt();
    lkl_cleanup();
    return rc;
}
