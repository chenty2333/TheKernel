/* Bounded, private RLIMIT_NOFILE fixture for the generated Linux errno tests. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <sys/resource.h>
#include <sys/syscall.h>
#include <unistd.h>

static unsigned long scratch[32]; /* valid aligned user storage for control arguments */
static struct rlimit original;
static int filled[32], count, limited;

static int prepare_fds(int full) {
    if (!full) return 0;
    if (getrlimit(RLIMIT_NOFILE, &original) || original.rlim_cur < 4) {
        fprintf(stderr, "errno-priority: unusable RLIMIT_NOFILE\n");
        return -1;
    }
    struct rlimit small = original;
    if (small.rlim_cur > 32) small.rlim_cur = 32;
    if (setrlimit(RLIMIT_NOFILE, &small)) { perror("setrlimit"); return -1; }
    limited = 1;
    for (;;) {
        int fd = dup(STDOUT_FILENO);
        if (fd < 0) {
            if (errno == EMFILE) return 0;
            perror("dup"); return -1;
        }
        if (count == 32) { fprintf(stderr, "fd limit not enforced\n"); return -1; }
        filled[count++] = fd;
    }
}

static int restore_fds(void) {
    if (!limited) return 0;
    while (count) {
        if (close(filled[--count])) { perror("close"); return -1; }
    }
    limited = 0;
    if (setrlimit(RLIMIT_NOFILE, &original)) { perror("restore limit"); return -1; }
    return 0;
}

static int check_result(const char *label, long rc, int expected, int returns_fd) {
    const int actual = errno;
    printf("THEKERNEL_ERRNO_OBS %s expected=%d observed=%d\n", label, expected, rc == -1 ? actual : 0);
    if (rc == -1 && actual == expected) return 0;
    if (returns_fd && rc >= 0) close((int)rc);
    fprintf(stderr, "errno-priority %s: rc=%ld errno=%d expected=%d\n", label, rc, actual, expected);
    return -1;
}
