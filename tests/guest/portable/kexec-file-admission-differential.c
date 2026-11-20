#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <linux/capability.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <unistd.h>

/* Enabled CONFIG_KEXEC_FILE profile only. Linux v7.2.3
 * kernel/kexec_file.c:218-272,364-407; fs/kernel_read_file.c:35-58.
 * No valid image, UNLOAD, ON_CRASH or reboot operation is ever submitted. */
#define BAD ((void *)(uintptr_t)1)
static void check(int good, const char *stage) {
    if (!good) {
        fprintf(stderr, "THEKERNEL_KEXEC_FILE_ADMISSION_FAIL %s errno=%d\n", stage, errno);
        exit(1);
    }
}
#define ERROR(call, expected, stage) do { errno = 0; long r_ = (call); \
    check(r_ == -1 && errno == (expected), (stage)); } while (0)
int main(void) {
    puts("THEKERNEL_ABI_CASE kexec_file_load.raw-differential");
    ERROR(syscall(SYS_kexec_file_load, -1, -1, 1, BAD, 1UL << 63), EINVAL, "flags-before-fd");
    ERROR(syscall(SYS_kexec_file_load, -1, -1, 1, BAD, 0), EBADF, "kernel-fd-before-command-copy");
    ERROR(syscall(SYS_kexec_file_load, -1, -1, 1, NULL, 0), EBADF, "kernel-fd-before-null-command");
    puts("THEKERNEL_ABI_ASSERT kexec_file_load.raw-differential FLAGS_FD_COMMAND_ORDER pass");
    /* Use an ordinary empty regular file. Reopening a memfd's proc magic
     * link is a separate VFS contract, not a prerequisite for image-error
     * ordering in kexec_file_load. */
    char path[] = "/tmp/thekernel-kexec-empty-XXXXXX";
    int writefd = mkstemp(path);
    check(writefd >= 0, "empty-file-create");
    check(close(writefd) == 0, "empty-file-close-writer");
    int readfd = open(path, O_RDONLY | O_CLOEXEC);
    check(readfd >= 0 && unlink(path) == 0, "readonly-empty-file");
    ERROR(syscall(SYS_kexec_file_load, readfd, -1, 1, BAD, 0), EINVAL, "empty-image-before-initrd-command");
    check(close(readfd) == 0, "empty-file-close");
    puts("THEKERNEL_ABI_ASSERT kexec_file_load.raw-differential EMPTY_IMAGE_REJECTION pass");
    pid_t child = fork(); check(child >= 0, "capability-fork");
    if (!child) {
        struct __user_cap_header_struct header = {_LINUX_CAPABILITY_VERSION_3, 0};
        struct __user_cap_data_struct caps[2] = {{0}, {0}};
        check(syscall(SYS_capset, &header, caps) == 0 &&
              syscall(SYS_capget, &header, caps) == 0 && !caps[0].effective && !caps[1].effective,
              "drop-capabilities");
        ERROR(syscall(SYS_kexec_file_load, -1, -1, 1, BAD, 1UL << 63), EPERM,
              "capability-before-flags-fd");
        _exit(0);
    }
    int status;
    check(waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) == 0,
          "capability-child-status");
    puts("THEKERNEL_ABI_ASSERT kexec_file_load.raw-differential CAPABILITY_BEFORE_ARGUMENTS pass");
    puts("THEKERNEL_ABI_RESULT kexec_file_load.raw-differential pass");
    puts("THEKERNEL_KEXEC_FILE_ADMISSION_DIFFERENTIAL_OK");
    return 0;
}
