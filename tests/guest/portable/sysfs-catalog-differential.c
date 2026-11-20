#define _GNU_SOURCE
#include <errno.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/syscall.h>
#include <unistd.h>

/* Requires CONFIG_SYSFS_SYSCALL=y. Linux v7.2.3 fs/filesystems.c:142-217
 * and mm/util.c:267-287. Compare lookup round trips, not provider order/count. */
#define BAD ((void *)(uintptr_t)1)
static void check(int good, const char *stage) {
    if (!good) {
        fprintf(stderr, "THEKERNEL_SYSFS_CATALOG_FAIL %s errno=%d\n", stage, errno);
        exit(1);
    }
}
#define ERROR(call, expected, stage) do { errno = 0; long r_ = (call); \
    check(r_ == -1 && errno == (expected), (stage)); } while (0)
int main(void) {
    puts("THEKERNEL_ABI_CASE sysfs.raw-differential");
    ERROR(syscall(SYS_sysfs, 4, BAD, BAD), EINVAL, "operation-before-copy");
    ERROR(syscall(SYS_sysfs, 1, BAD, BAD), EFAULT, "name-copy");
    ERROR(syscall(SYS_sysfs, 1, "", BAD), EINVAL, "empty-name-not-a-filesystem");
    ERROR(syscall(SYS_sysfs, 1, "thekernel-no-such-fs", BAD), EINVAL, "missing-name");
    char long_name[4097]; memset(long_name, 'x', sizeof(long_name)); long_name[4096] = 0;
    ERROR(syscall(SYS_sysfs, 1, long_name, BAD), EINVAL, "bounded-name-too-long");
    puts("THEKERNEL_ABI_ASSERT sysfs.raw-differential OPERATION_NAME_ADMISSION pass");
    long count = syscall(SYS_sysfs, 3, BAD, BAD);
    check(count > 0 && count < 65536, "catalog-count");
    check(syscall(SYS_sysfs, (1UL << 32) | 3, BAD, BAD) == count, "option-low32");
    long index = syscall(SYS_sysfs, 1, "ext4", BAD);
    check(index >= 0 && index < count, "ext4-name-index");
    char output[64]; memset(output, 0xa5, sizeof(output));
    check(syscall(SYS_sysfs, 2, (1UL << 32) | (unsigned long)index, output) == 0 &&
          memcmp(output, "ext4", 5) == 0, "ext4-index-name-nul");
    for (size_t i = 5; i < sizeof(output); ++i)
        check((unsigned char)output[i] == 0xa5, "copyout-stops-at-nul");
    ERROR(syscall(SYS_sysfs, 2, count, BAD), EINVAL, "index-before-output");
    ERROR(syscall(SYS_sysfs, 2, index, BAD), EFAULT, "valid-index-bad-output");
    puts("THEKERNEL_ABI_ASSERT sysfs.raw-differential CATALOG_ROUNDTRIP_AND_COPYOUT pass");
    puts("THEKERNEL_ABI_RESULT sysfs.raw-differential pass");
    puts("THEKERNEL_SYSFS_CATALOG_DIFFERENTIAL_OK");
    return 0;
}
