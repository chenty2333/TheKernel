#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <poll.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/epoll.h>
#include <sys/resource.h>
#include <sys/select.h>
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>

/* Native x86_64 syscall ABI, Linux v7.2.3:
 * fs/select.c:621-810,974-1039,1092-1114 orders timeout/mask/nfds/copy;
 * fs/eventpoll.c:2492-2533,2770-2890 orders mask/fd/count/range/type.
 * Use zero timeouts and a ready pipe: no scheduling or elapsed-time oracle.
 */
#ifndef SYS_epoll_pwait2
#define SYS_epoll_pwait2 441
#endif
#define BAD ((void *)(uintptr_t)1)
#define BAD_RANGE ((void *)(uintptr_t)UINT64_MAX)
static const char *active;
static void check(int good, const char *stage) {
    if (!good) {
        fprintf(stderr, "THEKERNEL_IO_MPX_FAIL %s %s errno=%d\n", active, stage, errno);
        exit(1);
    }
}
#define ERROR(call, expected, stage) do { \
    errno = 0; long result_ = (call); \
    check(result_ == -1 && errno == (expected), (stage)); \
} while (0)
static void begin(const char *name) {
    active = name; printf("THEKERNEL_ABI_CASE %s.raw-differential\n", name);
}
static void mark(const char *name) {
    printf("THEKERNEL_ABI_ASSERT %s.raw-differential %s pass\n", active, name);
}
static void done(void) { printf("THEKERNEL_ABI_RESULT %s.raw-differential pass\n", active); }

static void poll_cases(int readfd, int closedfd) {
    struct timespec zero = {0}, negative = {.tv_sec = -1};
    struct rlimit limit;
    check(getrlimit(RLIMIT_NOFILE, &limit) == 0 && limit.rlim_cur < UINT_MAX,
          "bounded-nofile-fixture");
    uint64_t mask = 0, before, after;
    check(syscall(SYS_rt_sigprocmask, SIG_SETMASK, NULL, &before, 8) == 0, "read-mask");
    for (int variant = 0; variant < 2; ++variant) {
        begin(variant ? "ppoll" : "poll");
        if (variant) {
            ERROR(syscall(SYS_ppoll, BAD, 1, BAD, BAD, 7), EFAULT, "timeout-before-mask");
            ERROR(syscall(SYS_ppoll, BAD, 1, &negative, BAD, 8), EINVAL, "negative-timeout");
            ERROR(syscall(SYS_ppoll, BAD, 1, &zero, BAD, 7), EINVAL, "mask-size-before-copy");
            ERROR(syscall(SYS_ppoll, BAD, 1, &zero, BAD, 8), EFAULT, "mask-copy-before-fds");
            check(syscall(SYS_ppoll, BAD, 0, &zero, NULL, 7) == 0, "null-mask-ignores-size");
            mark("TIMEOUT_MASK_ORDER");
        }
        long nr = variant ? SYS_ppoll : SYS_poll;
        unsigned long timeout = variant ? (unsigned long)&zero : 0;
        ERROR(syscall(nr, BAD, limit.rlim_cur + 1, timeout, NULL, 0), EINVAL, "limit-before-copy");
        ERROR(syscall(nr, BAD, 1, timeout, NULL, 0), EFAULT, "bad-array");
        check(syscall(nr, BAD, 0, timeout, NULL, 0) == 0, "zero-count-ignores-array");
        mark("COUNT_BEFORE_COPY");
        struct pollfd fds[3] = {
            {.fd = -2, .events = POLLIN, .revents = 0x1234},
            {.fd = closedfd, .events = 0, .revents = 0x1234},
            {.fd = readfd, .events = POLLIN, .revents = 0x1234},
        };
        check(syscall(nr, fds, 3, timeout, variant ? &mask : NULL, 8) == 2,
              "count-invalid-and-ready");
        check(fds[0].revents == 0 && fds[1].revents == POLLNVAL &&
              fds[2].revents == POLLIN && fds[0].fd == -2 && fds[2].fd == readfd &&
              fds[2].events == POLLIN, "revents-only-copyout");
        mark("NEGATIVE_INVALID_READY");
        if (variant) {
            check(zero.tv_sec == 0 && zero.tv_nsec == 0 &&
                  syscall(SYS_rt_sigprocmask, SIG_SETMASK, NULL, &after, 8) == 0 &&
                  before == after, "timeout-and-mask-restored");
            mark("MASK_RESTORED");
        }
        done();
    }
}

static void select_cases(int readfd) {
    struct timeval tv = {0}, bad_tv = {.tv_sec = -1};
    struct timespec ts = {0}, bad_ts = {.tv_nsec = 1000000000};
    struct { const void *mask; size_t bytes; } pack = {BAD, 7};
    uint64_t mask = 0, before, after;
    check(syscall(SYS_rt_sigprocmask, SIG_SETMASK, NULL, &before, 8) == 0, "read-mask");
    begin("select");
    ERROR(syscall(SYS_select, -1, BAD, BAD, BAD, BAD), EFAULT, "timeout-before-nfds");
    ERROR(syscall(SYS_select, 0, BAD, BAD, BAD, &bad_tv), EINVAL, "negative-timeout");
    ERROR(syscall(SYS_select, -1, BAD, BAD, BAD, &tv), EINVAL, "negative-nfds-before-sets");
    check(syscall(SYS_select, 0, BAD, BAD, BAD, &tv) == 0, "zero-nfds-ignores-sets");
    mark("TIMEOUT_NFDS_COPY_ORDER");
    fd_set reads;
    FD_ZERO(&reads); FD_SET(readfd, &reads);
    check(syscall(SYS_select, readfd + 1, &reads, NULL, NULL, &tv) == 1 &&
          FD_ISSET(readfd, &reads) && tv.tv_sec == 0 && tv.tv_usec == 0, "ready-read-and-timeout");
    mark("READY_SET_AND_TIMEOUT"); done();

    begin("pselect6");
    ERROR(syscall(SYS_pselect6, -1, BAD, BAD, BAD, &bad_ts, BAD), EFAULT, "argpack-before-timeout");
    ERROR(syscall(SYS_pselect6, -1, BAD, BAD, BAD, BAD, &pack), EFAULT, "timeout-before-mask-size");
    ERROR(syscall(SYS_pselect6, -1, BAD, BAD, BAD, &bad_ts, &pack), EINVAL, "invalid-timeout");
    ERROR(syscall(SYS_pselect6, -1, BAD, BAD, BAD, &ts, &pack), EINVAL, "mask-size-before-nfds");
    pack.bytes = 8;
    ERROR(syscall(SYS_pselect6, -1, BAD, BAD, BAD, &ts, &pack), EFAULT, "mask-copy-before-nfds");
    pack.mask = NULL; pack.bytes = 7;
    check(syscall(SYS_pselect6, 0, BAD, BAD, BAD, &ts, &pack) == 0, "null-mask-ignores-size");
    mark("ARGPACK_TIMEOUT_MASK_ORDER");
    pack.mask = &mask; pack.bytes = 8;
    FD_ZERO(&reads); FD_SET(readfd, &reads);
    check(syscall(SYS_pselect6, readfd + 1, &reads, NULL, NULL, &ts, &pack) == 1 &&
          FD_ISSET(readfd, &reads) && ts.tv_sec == 0 && ts.tv_nsec == 0, "ready-set");
    check(syscall(SYS_rt_sigprocmask, SIG_SETMASK, NULL, &after, 8) == 0 &&
          before == after, "mask-restored");
    mark("READY_SET_MASK_RESTORED"); done();
}

static long wait_call(int kind, int fd, void *events, int count, const void *mask, size_t bytes) {
    struct timespec zero = {0};
    if (kind == 0) return syscall(SYS_epoll_wait, fd, events, count, 0);
    if (kind == 1) return syscall(SYS_epoll_pwait, fd, events, count, 0, mask, bytes);
    return syscall(SYS_epoll_pwait2, fd, events, count, &zero, mask, bytes);
}

static void epoll_cases(int readfd) {
    begin("epoll_create");
    ERROR(syscall(SYS_epoll_create, 0), EINVAL, "zero-size");
    ERROR(syscall(SYS_epoll_create, -1), EINVAL, "negative-size");
    int legacy = syscall(SYS_epoll_create, 1);
    check(legacy >= 0 && fcntl(legacy, F_GETFD) == 0, "legacy-no-cloexec");
    mark("SIZE_AND_FD_FLAGS"); check(close(legacy) == 0, "close-legacy"); done();
    begin("epoll_create1");
    ERROR(syscall(SYS_epoll_create1, O_NONBLOCK), EINVAL, "unsupported-flags");
    int epfd = syscall(SYS_epoll_create1, EPOLL_CLOEXEC);
    check(epfd >= 0 && fcntl(epfd, F_GETFD) == FD_CLOEXEC, "cloexec");
    mark("FLAGS_AND_CLOEXEC"); done();
    struct epoll_event entry = {.events = EPOLLIN, .data.u64 = UINT64_C(0x123456789abcdef0)};
    uint64_t mask = 0, before, after;
    check(syscall(SYS_rt_sigprocmask, SIG_SETMASK, NULL, &before, 8) == 0, "read-mask");
    for (int kind = 0; kind < 3; ++kind) {
        begin(kind == 0 ? "epoll_wait" : kind == 1 ? "epoll_pwait" : "epoll_pwait2");
        if (kind == 2) {
            struct timespec negative = {.tv_sec = -1};
            ERROR(syscall(SYS_epoll_pwait2, -1, BAD, 0, BAD, BAD, 7), EFAULT, "timeout-before-mask");
            ERROR(syscall(SYS_epoll_pwait2, -1, BAD, 0, &negative, BAD, 7), EINVAL, "negative-timeout");
            mark("TIMEOUT_BEFORE_MASK");
        }
        if (kind) {
            ERROR(wait_call(kind, -1, BAD, 0, BAD, 7), EINVAL, "mask-size-before-fd");
            ERROR(wait_call(kind, -1, BAD, 0, BAD, 8), EFAULT, "mask-copy-before-fd");
            mark("MASK_BEFORE_FD");
        }
        ERROR(wait_call(kind, -1, BAD_RANGE, 0, NULL, 7), EBADF, "fd-before-count");
        ERROR(wait_call(kind, epfd, BAD_RANGE, 0, NULL, 7), EINVAL, "count-before-range");
        ERROR(wait_call(kind, epfd, BAD_RANGE, 1, NULL, 7), EFAULT, "invalid-address-range");
        ERROR(wait_call(kind, readfd, BAD_RANGE, 1, NULL, 7), EFAULT, "range-before-type");
        struct { struct epoll_event event; unsigned char guard[8]; } output;
        ERROR(wait_call(kind, readfd, &output.event, 1, NULL, 7), EINVAL, "not-epoll");
        mark("FD_COUNT_RANGE_TYPE_ORDER");
        check(wait_call(kind, epfd, BAD, 1, NULL, 7) == 0, "empty-does-not-copy-unmapped-output");
        mark("EMPTY_DEFERS_COPYOUT");
        check(epoll_ctl(epfd, EPOLL_CTL_ADD, readfd, &entry) == 0, "watch-ready-pipe");
        ERROR(wait_call(kind, epfd, BAD, 1, NULL, 0), EFAULT, "ready-copyout-fault");
        memset(&output, 0xa5, sizeof(output));
        check(wait_call(kind, epfd, &output.event, 1, &mask, 8) == 1 &&
              output.event.events == EPOLLIN && output.event.data.u64 == entry.data.u64,
              "ready-event-after-copyout-fault");
        for (size_t i = 0; i < sizeof(output.guard); ++i)
            check(output.guard[i] == 0xa5, "native-event-width");
        check(syscall(SYS_rt_sigprocmask, SIG_SETMASK, NULL, &after, 8) == 0 && before == after,
              "mask-restored");
        mark("READY_RECORD_AND_RETRY");
        check(epoll_ctl(epfd, EPOLL_CTL_DEL, readfd, NULL) == 0, "unwatch");
        done();
    }
    check(close(epfd) == 0, "close-epoll");
}

int main(void) {
    active = "setup";
    int fds[2]; check(pipe2(fds, O_CLOEXEC | O_NONBLOCK) == 0, "pipe");
    check(fds[0] < FD_SETSIZE, "select-fixture-range");
    int closedfd = dup(fds[0]); check(closedfd >= 0 && close(closedfd) == 0, "closed-fixture");
    check(write(fds[1], "x", 1) == 1, "make-readable");
    poll_cases(fds[0], closedfd);
    select_cases(fds[0]);
    epoll_cases(fds[0]);
    char byte; check(read(fds[0], &byte, 1) == 1 && byte == 'x', "readiness-keeps-data");
    check(close(fds[0]) == 0 && close(fds[1]) == 0, "close-pipe");
    puts("THEKERNEL_IO_MPX_DIFFERENTIAL_OK");
    return 0;
}
