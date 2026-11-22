/* Private resources and ABI storage for the fixed native x86-64 Linux errno cases. */
#if !defined(__linux__) || !defined(__x86_64__) || !defined(__LP64__)
#error "these errno fixtures require the native x86-64 Linux userspace ABI"
#endif
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <poll.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/resource.h>
#include <sys/socket.h>
#include <sys/syscall.h>
#include <sys/uio.h>
#include <sys/wait.h>
#include <unistd.h>

/* The native kernel uses a one-word signal set and signed 64-bit time
 * fields. Keep zero input storage separate from scratch copyout buffers. */
#if !defined(ERRNO_SELECTED_FIXTURES) || defined(ERRNO_NEED_wait_sigset)
static const unsigned long wait_sigset = 1UL << (SIGUSR1 - 1);
#endif /* ERRNO_NEED_wait_sigset */
#if !defined(ERRNO_SELECTED_FIXTURES) || defined(ERRNO_NEED_zero_time)
static const long zero_time[4];
#endif /* ERRNO_NEED_zero_time */
#ifndef ERRNO_CONTROLS
#if !defined(ERRNO_SELECTED_FIXTURES) || defined(ERRNO_NEED_scratch)
static unsigned long scratch[512];
#endif /* ERRNO_NEED_scratch */
#if !defined(ERRNO_SELECTED_FIXTURES) || defined(ERRNO_NEED_empty_sigset)
static const unsigned long empty_sigset;
#endif /* ERRNO_NEED_empty_sigset */
#if !defined(ERRNO_SELECTED_FIXTURES) || defined(ERRNO_NEED_negative_time)
static const long negative_time[4] = {-1, 0, 0, 0};
#endif /* ERRNO_NEED_negative_time */
#if !defined(ERRNO_SELECTED_FIXTURES) || defined(ERRNO_NEED_negative_expiration)
static const long negative_expiration[4] = {0, 0, -1, 0};
#endif /* ERRNO_NEED_negative_expiration */
#if !defined(ERRNO_SELECTED_FIXTURES) || defined(ERRNO_NEED_invalid_nsec)
static const long invalid_nsec[2] = {0, 1000000000L};
#endif /* ERRNO_NEED_invalid_nsec */
#if !defined(ERRNO_SELECTED_FIXTURES) || defined(ERRNO_NEED_negative_usec)
static const long negative_usec[2] = {0, -1};
#endif /* ERRNO_NEED_negative_usec */
#if !defined(ERRNO_SELECTED_FIXTURES) || defined(ERRNO_NEED_immediate_timeout)
static long immediate_timeout[2];
#endif /* ERRNO_NEED_immediate_timeout */
#if !defined(ERRNO_SELECTED_FIXTURES) || defined(ERRNO_NEED_ignored_pollfd)
static struct pollfd ignored_pollfd = {.fd = -1};
#endif /* ERRNO_NEED_ignored_pollfd */
#if !defined(ERRNO_SELECTED_FIXTURES) || defined(ERRNO_NEED_invalid_altstack)
static const stack_t invalid_altstack = {.ss_flags = 4};
#endif /* ERRNO_NEED_invalid_altstack */
#if !defined(ERRNO_SELECTED_FIXTURES) || defined(ERRNO_NEED_small_altstack)
static const stack_t small_altstack = {.ss_sp = scratch, .ss_size = 1};
#endif /* ERRNO_NEED_small_altstack */
#if !defined(ERRNO_SELECTED_FIXTURES) || defined(ERRNO_NEED_ids)
static unsigned int ids[3];
#endif /* ERRNO_NEED_ids */
/* Even a target which forgets the iovcnt check sees bounded zero-length I/O. */
#if !defined(ERRNO_SELECTED_FIXTURES) || defined(ERRNO_NEED_empty_iovs)
static const struct iovec empty_iovs[1025];
#endif /* ERRNO_NEED_empty_iovs */
#if !defined(ERRNO_SELECTED_FIXTURES) || defined(ERRNO_NEED_negative_iov)
static const struct iovec negative_iov[] = {{.iov_base = scratch, .iov_len = (size_t)-1}};
#endif /* ERRNO_NEED_negative_iov */
#endif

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
            if (errno != EMFILE) { perror("dup"); return -1; }
            /* A dup error by itself does not prove the advertised table
             * is full. Check independently, including descriptors 0–2. */
            for (int slot = 0; slot < (int)small.rlim_cur; slot++) {
                if (fcntl(slot, F_GETFD) < 0) {
                    fprintf(stderr, "errno-priority: fd %d not verified occupied\n", slot);
                    return -1;
                }
            }
            return 0;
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

#if !defined(ERRNO_SELECTED_FIXTURES) || defined(ERRNO_NEED_close_unexpected_fd)
static int close_unexpected_fd(long fd) {
    /* A newly allocated descriptor cannot alias a capture descriptor. */
    if (fd <= STDERR_FILENO || fd > INT_MAX) {
        fprintf(stderr, "errno-priority: invalid returned descriptor %ld\n", fd);
        return -1;
    }
    if (close((int)fd)) { perror("close unexpected fixture fd"); return -1; }
    return 0;
}
#endif /* ERRNO_NEED_close_unexpected_fd */

#if !defined(ERRNO_SELECTED_FIXTURES) || defined(ERRNO_NEED_close_pair)
static int close_pair(const int fds[2]) {
    int failed = 0;
    for (int i = 0; i < 2; i++) {
        if (fds[i] >= 0 && close_unexpected_fd(fds[i])) failed = -1;
    }
    return failed;
}
#endif /* ERRNO_NEED_close_pair */

#if !defined(ERRNO_SELECTED_FIXTURES) || defined(ERRNO_NEED_wait_signal)
struct wait_signal_state {
    struct sigaction disposition;
    sigset_t mask;
};

static void wait_signal_handler(int signum) {
    (void)signum; /* Harmless if the target unexpectedly unblocks SIGUSR1. */
}

static int check_wait_pending(int expected) {
    sigset_t pending;
    if (sigpending(&pending)) return -1;
    if (sigismember(&pending, SIGUSR1) != expected) {
        errno = EIO;
        return -1;
    }
    return 0;
}

static int restore_wait_signal(const struct wait_signal_state *state) {
    struct sigaction ignore = {.sa_handler = SIG_IGN};
    /* Setting SIG_IGN discards any queued signal, even when it is blocked.
     * Cleanup neither waits nor calls the syscall under test. */
    if (sigemptyset(&ignore.sa_mask) || sigaction(SIGUSR1, &ignore, NULL) ||
        check_wait_pending(0) || sigaction(SIGUSR1, &state->disposition, NULL) ||
        sigprocmask(SIG_SETMASK, &state->mask, NULL)) {
        perror("restore wait-signal fixture");
        return -1;
    }
    return 0;
}

static int prepare_wait_signal(struct wait_signal_state *state) {
    sigset_t block;
    struct sigaction temporary = {.sa_handler = wait_signal_handler};
    if (sigemptyset(&block) || sigaddset(&block, SIGUSR1) ||
        sigprocmask(SIG_BLOCK, &block, &state->mask)) {
        perror("block wait-signal fixture");
        return -1;
    }
    /* Don't discard inherited pending signals. */
    if (check_wait_pending(0) || sigemptyset(&temporary.sa_mask) ||
        sigaction(SIGUSR1, &temporary, &state->disposition)) {
        perror("prepare wait-signal fixture");
        if (sigprocmask(SIG_SETMASK, &state->mask, NULL)) perror("restore signal mask");
        return -1;
    }
    if (raise(SIGUSR1) || check_wait_pending(1)) {
        perror("queue wait-signal fixture");
        restore_wait_signal(state);
        return -1;
    }
    return 0;
}

#endif /* ERRNO_NEED_wait_signal */
#ifndef ERRNO_CONTROLS
#if !defined(ERRNO_SELECTED_FIXTURES) || defined(ERRNO_NEED_child)
static pid_t fixture_child(void) {
    pid_t child = fork();
    if (!child) _exit(0);
    return child;
}

static int reap_child(pid_t child) {
    pid_t result;
    do {
        result = waitpid(child, NULL, 0);
    } while (result < 0 && errno == EINTR);
    /* The probed wait may itself have already reaped the fixture child. */
    return result == child || (result < 0 && errno == ECHILD) ? 0 : -1;
}

#endif /* ERRNO_NEED_child */
#ifdef ERRNO_STANDALONE
static int setup_failure(const char *label) {
    printf("ERRNO_SETUP_ERROR %s\n", label);
    return 1;
}
#else
static int check_result(const char *label, long rc, int expected, int returns_fd) {
    const int actual = errno;
    printf("THEKERNEL_ERRNO_OBS %s expected=%d observed=%d\n", label, expected, rc == -1 ? actual : 0);
    if (rc == -1 && actual == expected) return 0;
    fprintf(stderr, "errno-priority %s: rc=%ld errno=%d expected=%d\n", label, rc, actual, expected);
    if (returns_fd && rc >= 0 && close_unexpected_fd(rc)) exit(EXIT_FAILURE);
    return -1;
}
#endif
#endif /* !ERRNO_CONTROLS */
