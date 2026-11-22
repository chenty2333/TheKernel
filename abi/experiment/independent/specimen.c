#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/eventfd.h>
#include <sys/resource.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/time.h>
#include <sys/timerfd.h>
#include <unistd.h>

#if !defined(__x86_64__) || defined(__ILP32__)
#error This specimen is for Linux x86-64 LP64 only.
#endif
_Static_assert(O_CLOEXEC == 0x80000 && O_NONBLOCK == 0x800 && O_DIRECT == 0x4000 &&
               O_APPEND == 0x400 && O_NOCTTY == 0x100 && O_DIRECTORY == 0x10000,
               "unexpected x86-64 fcntl constants");
_Static_assert(EFD_CLOEXEC == O_CLOEXEC && EFD_NONBLOCK == O_NONBLOCK &&
               EFD_SEMAPHORE == 1 && TFD_CLOEXEC == O_CLOEXEC && TFD_NONBLOCK == O_NONBLOCK,
               "unexpected x86-64 descriptor flags");
_Static_assert(CLOCK_REALTIME == 0 && CLOCK_MONOTONIC == 1 && CLOCK_BOOTTIME == 7 &&
               RUSAGE_SELF == 0 && RUSAGE_CHILDREN == -1 && RUSAGE_THREAD == 1 &&
               ITIMER_REAL == 0 && ITIMER_VIRTUAL == 1 && ITIMER_PROF == 2,
               "unexpected x86-64 clock or usage selectors");
_Static_assert(sizeof(struct rusage) == 144 && sizeof(struct itimerval) == 32,
               "unexpected x86-64 output structures");

enum signature {
    P_PIPE2, P_READLINKAT, P_EVENTFD2, P_DUP3, P_RT_SIGPENDING, P_GETRUSAGE,
    P_TIMERFD_CREATE, P_GETITIMER,
};

static const char *const signatures[] = {
    "pipe2", "readlinkat", "eventfd2", "dup3", "rt_sigpending", "getrusage",
    "timerfd_create", "getitimer",
};

struct probe {
    enum signature signature;
    int args[4];
};
#include "bank_generated.h"
enum { CASE_COUNT = sizeof(cases) / sizeof(cases[0]), DIAGNOSTIC_SIZE = 128 };

struct result {
    long raw;
    const char *token;
    char diagnostic[DIAGNOSTIC_SIZE];
};

static long raw(long number, long a, long b, long c, long d)
{
    register long fourth __asm__("r10") = d;
    long result;
    __asm__ volatile ("syscall" : "=a"(result)
                      : "0"(number), "D"(a), "S"(b), "d"(c), "r"(fourth)
                      : "rcx", "r11", "memory", "cc");
    return result;
}

static void hex(char *dest, const unsigned char *bytes, size_t count)
{
    static const char digits[] = "0123456789abcdef";
    for (size_t i = 0; i < count; ++i) {
        *dest++ = digits[bytes[i] >> 4];
        *dest++ = digits[bytes[i] & 15];
    }
    *dest = 0;
}

static void close_owned(int fd)
{
    if (fd > STDERR_FILENO)
        close(fd);
}

static int describe_fd(int fd)
{
    if (fd < 0)
        return -1;
    const int flags = fcntl(fd, F_GETFD);
    const int status = fcntl(fd, F_GETFL);
    if (flags < 0 || status < 0)
        return -1;
    return (flags & FD_CLOEXEC ? 1 : 0) | (status & O_NONBLOCK ? 2 : 0);
}

static void check_pipe(const int *args, struct result *out)
{
    int fds[2] = {-1, -1};
    out->raw = raw(SYS_pipe2, args[1] ? 0 : (long)fds, args[0], 0, 0);
    if (out->raw == 0 && !args[1]) {
        snprintf(out->diagnostic, sizeof(out->diagnostic), "fdflags=%d,%d",
                 describe_fd(fds[0]), describe_fd(fds[1]));
        close_owned(fds[0]);
        if (fds[1] != fds[0])
            close_owned(fds[1]);
    }
}

static const char *const paths[] = {"link", "ordinary-file", "missing-file"};
struct fixture {
    int dir;
    int file;
    int closed;
    bool ok;
};

static struct fixture make_fixture(void)
{
    /* The launch directory is a writable, private VM copy. A preexisting name
       means the carrier wasn't clean; do not start using an unknown fixture. */
    struct fixture fixture = {.dir = -1, .file = -1, .closed = -1};
    if (mkdir("abi-independent-fixture", 0700) != 0)
        return fixture;
    fixture.dir = open("abi-independent-fixture", O_RDONLY | O_DIRECTORY | O_CLOEXEC);
    if (fixture.dir < 0 || fchdir(fixture.dir) != 0)
        return fixture;
    fixture.file = open(paths[1], O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC, 0600);
    if (fixture.file < 0 || symlink(paths[1], paths[0]) != 0)
        return fixture;
    fixture.closed = open(paths[1], O_RDONLY | O_CLOEXEC);
    fixture.ok = fixture.closed >= 0 && close(fixture.closed) == 0;
    return fixture;
}

static void check_readlink(const int *args, const struct fixture *fixture, struct result *out)
{
    if (!fixture->ok) {
        out->token = "u:readlink-fixture";
        return;
    }
    /* The closed number may be reused transiently by other cases, but they
       close what they own before the next row. Only this case uses its number. */
    const int all_dirfd[] = {AT_FDCWD, fixture->dir, fixture->closed, fixture->file};
    unsigned char buffer[32] = {0};
    out->raw = raw(SYS_readlinkat, all_dirfd[args[0]], (long)paths[args[1]],
                   args[2] ? 0 : (long)buffer, args[3]);
    if (out->raw > 0 && !args[2] && out->raw <= args[3])
        hex(out->diagnostic, buffer, out->raw);
}

static void check_fd_creation(long number, const int *args, struct result *out)
{
    out->raw = raw(number, args[0], args[1], 0, 0);
    if (out->raw >= 0) {
        out->token = "fd:ok";
        snprintf(out->diagnostic, sizeof(out->diagnostic), "fdflags=%d", describe_fd(out->raw));
        close_owned(out->raw);
    }
}

static void check_dup(const int *args, struct result *out)
{
    const int open_source = open(".", O_RDONLY | O_DIRECTORY | O_CLOEXEC);
    const int target = open(".", O_RDONLY | O_DIRECTORY | O_CLOEXEC);
    const int closed_source = open(".", O_RDONLY | O_DIRECTORY | O_CLOEXEC);
    if (open_source < 0 || target < 0 || closed_source < 0 || close(closed_source) != 0 ||
        (args[1] == 0 && close(target) != 0)) {
        out->token = "u:dup-fixture";
        close_owned(open_source);
        close_owned(target);
        close_owned(closed_source);
        return;
    }
    const int oldfds[] = {open_source, closed_source, -1};
    const int oldfd = oldfds[args[0]];
    const int newfds[] = {target, target, oldfd, -1};
    const int newfd = newfds[args[1]];
    out->raw = raw(SYS_dup3, oldfd, newfd, args[2], 0);
    if (out->raw >= 0) {
        out->token = out->raw == newfd ? "fd:ok" : "fd:wrong";
        snprintf(out->diagnostic, sizeof(out->diagnostic), "fdflags=%d", describe_fd(out->raw));
    }
    close_owned(open_source);
    close_owned(target);
    close_owned(closed_source);
}

static void check_pending(const int *args, struct result *out)
{
    static int pending;
    if (args[0] && !pending) {
        sigset_t mask;
        pending = (sigemptyset(&mask) == 0 && sigaddset(&mask, SIGUSR1) == 0 &&
                   sigprocmask(SIG_BLOCK, &mask, NULL) == 0 && kill(getpid(), SIGUSR1) == 0)
                  ? 1 : -1;
    }
    if (pending == -1) {
        out->token = "u:signal-fixture";
        return;
    }
    uint64_t mask[2] = {0, 0};
    out->raw = raw(SYS_rt_sigpending, args[1] ? 0 : (long)mask, args[2], 0, 0);
    if (out->raw == 0 && !args[1])
        hex(out->diagnostic, (const unsigned char *)mask, sizeof(mask));
}

static void check_usage(const int *args, struct result *out)
{
    struct rusage usage = {0};
    out->raw = raw(SYS_getrusage, args[0], args[1] ? 0 : (long)&usage, 0, 0);
    /* No subprocesses are started. Runtime-dependent usage is not compared. */
    if (out->raw == 0 && !args[1] && args[0] == RUSAGE_CHILDREN) {
        const int empty = !usage.ru_utime.tv_sec && !usage.ru_utime.tv_usec &&
                          !usage.ru_stime.tv_sec && !usage.ru_stime.tv_usec &&
                          !usage.ru_maxrss && !usage.ru_nvcsw && !usage.ru_nivcsw;
        snprintf(out->diagnostic, sizeof(out->diagnostic), "empty=%d", empty);
    }
}

static void check_timer(const int *args, struct result *out)
{
    struct itimerval timer = {0};
    out->raw = raw(SYS_getitimer, args[0], args[1] ? 0 : (long)&timer, 0, 0);
    if (out->raw == 0 && !args[1]) {
        snprintf(out->diagnostic, sizeof(out->diagnostic), "timer=%ld,%ld,%ld,%ld",
                 timer.it_interval.tv_sec, timer.it_interval.tv_usec,
                 timer.it_value.tv_sec, timer.it_value.tv_usec);
    }
}

int main(void)
{
    if (setvbuf(stdout, NULL, _IOLBF, 0) != 0)
        return 1;
    const struct fixture fixture = make_fixture();
    printf(FRAME "\tBEGIN\t" BANK_ID "\t%d\n", CASE_COUNT);
    for (int i = 0; i < CASE_COUNT; ++i) {
        const struct probe *probe = &cases[i];
        const int *args = probe->args;
        struct result out = {.diagnostic = "-"};
        switch (probe->signature) {
        case P_PIPE2:           check_pipe(args, &out); break;
        case P_READLINKAT:      check_readlink(args, &fixture, &out); break;
        case P_EVENTFD2:        check_fd_creation(SYS_eventfd2, args, &out); break;
        case P_DUP3:            check_dup(args, &out); break;
        case P_RT_SIGPENDING:   check_pending(args, &out); break;
        case P_GETRUSAGE:       check_usage(args, &out); break;
        case P_TIMERFD_CREATE:  check_fd_creation(SYS_timerfd_create, args, &out); break;
        case P_GETITIMER:       check_timer(args, &out); break;
        }
        printf(FRAME "\tROW\t%03d\t%s\t", i, signatures[probe->signature]);
        if (out.token)
            printf("%s", out.token);
        else
            printf("r:%ld", out.raw);
        printf("\t%s\n", out.diagnostic);
    }
    printf(FRAME "\tEND\t" BANK_ID "\t%d\n", CASE_COUNT);
    close_owned(fixture.dir);
    close_owned(fixture.file);
    return fflush(stdout) == 0 ? 0 : 1;
}
