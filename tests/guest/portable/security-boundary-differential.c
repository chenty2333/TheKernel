#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <linux/bpf.h>
#include <linux/filter.h>
#include <linux/perf_event.h>
#include <linux/seccomp.h>
#include <linux/userfaultfd.h>
#include <poll.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/prctl.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <unistd.h>

/* Linux v7.2.3 kernel/seccomp.c:2062-2129;
 * mm/userfaultfd.c:4443-4503; kernel/bpf/syscall.c:6354-6399;
 * kernel/events/core.c:13590-13625,13710-13713,13890-13925.
 * This enabled-feature guest profile needs ordinary root BPF/perf authority.
 * Permission denials on a restricted host are failures, never skipped passes.
 */
#define BAD ((void *)(uintptr_t)1)
static const char *active;
static void check(int good, const char *stage) {
    if (!good) {
        fprintf(stderr, "THEKERNEL_SECURITY_BOUNDARY_FAIL %s %s errno=%d\n", active, stage, errno);
        exit(1);
    }
}
#define ERROR(call, expected, stage) do { errno = 0; long r_ = (long)(call); \
    check(r_ == -1 && errno == (expected), (stage)); } while (0)
static void begin(const char *name) { active = name; printf("THEKERNEL_ABI_CASE %s.raw-differential\n", name); }
static void mark(const char *name) { printf("THEKERNEL_ABI_ASSERT %s.raw-differential %s pass\n", active, name); }
static void done(void) { printf("THEKERNEL_ABI_RESULT %s.raw-differential pass\n", active); }

static void seccomp_case(void) {
    begin("seccomp");
    ERROR(syscall(SYS_seccomp, -1, 0, BAD), EINVAL, "operation-before-copy");
    ERROR(syscall(SYS_seccomp, SECCOMP_GET_ACTION_AVAIL, 1, BAD), EINVAL, "flags-before-action-copy");
    ERROR(syscall(SYS_seccomp, SECCOMP_GET_ACTION_AVAIL, 0, BAD), EFAULT, "action-copy");
    uint32_t action = SECCOMP_RET_ALLOW;
    check(syscall(SYS_seccomp, SECCOMP_GET_ACTION_AVAIL, 0, &action) == 0 && action == SECCOMP_RET_ALLOW,
          "allow-action-available");
    action |= 1;
    ERROR(syscall(SYS_seccomp, SECCOMP_GET_ACTION_AVAIL, 0, &action), EOPNOTSUPP, "action-not-masked");
    ERROR(syscall(SYS_seccomp, SECCOMP_GET_NOTIF_SIZES, 1, BAD), EINVAL, "flags-before-size-copy");
    struct { struct seccomp_notif_sizes sizes; unsigned char guard[8]; } out;
    memset(&out, 0xa5, sizeof(out));
    check(syscall(SYS_seccomp, SECCOMP_GET_NOTIF_SIZES, 0, &out.sizes) == 0 &&
          out.sizes.seccomp_notif == 80 && out.sizes.seccomp_notif_resp == 24 &&
          out.sizes.seccomp_data == 64, "notification-wire-sizes");
    for (size_t i = 0; i < sizeof(out.guard); ++i) check(out.guard[i] == 0xa5, "sizes-copyout-width");
    mark("QUERY_ADMISSION_AND_LAYOUT");
    pid_t child = fork(); check(child >= 0, "filter-fork");
    if (!child) {
        struct sock_filter instructions[] = {
            BPF_STMT(BPF_LD | BPF_W | BPF_ABS, offsetof(struct seccomp_data, nr)),
            BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, SYS_getppid, 0, 1),
            BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_ERRNO | EACCES),
            BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_ALLOW),
        };
        struct sock_fprog program = {.len = 4, .filter = instructions};
        check(prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0 &&
              syscall(SYS_seccomp, SECCOMP_SET_MODE_FILTER, 0, &program) == 0, "install-filter");
        ERROR(syscall(SYS_getppid), EACCES, "filter-enforces-errno");
        check(syscall(SYS_getpid) > 0, "filter-preserves-allow"); _exit(0);
    }
    int status;
    check(waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) == 0,
          "filter-child-status");
    check(syscall(SYS_getppid) > 0, "parent-not-filtered");
    mark("CHILD_FILTER_ERRNO_AND_PARENT_ISOLATION"); done();
}

static void userfault_case(void) {
    begin("userfaultfd");
    ERROR(syscall(SYS_userfaultfd, UFFD_USER_MODE_ONLY | 2), EINVAL, "user-mode-invalid-flag");
    int fd = syscall(SYS_userfaultfd, UFFD_USER_MODE_ONLY | O_NONBLOCK | O_CLOEXEC);
    check(fd >= 0 && fcntl(fd, F_GETFD) == FD_CLOEXEC &&
          (fcntl(fd, F_GETFL) & (O_ACCMODE | O_NONBLOCK)) == (O_RDONLY | O_NONBLOCK),
          "user-mode-fd-flags");
    struct pollfd pollfd = {.fd = fd, .events = POLLIN};
    check(poll(&pollfd, 1, 0) == 1 && pollfd.revents == POLLERR, "unnegotiated-poll-error");
    struct uffdio_api api = {.api = UFFD_API};
    check(ioctl(fd, UFFDIO_API, &api) == 0 && api.api == UFFD_API &&
          (api.ioctls & ((1ULL << _UFFDIO_REGISTER) | (1ULL << _UFFDIO_UNREGISTER))) ==
          ((1ULL << _UFFDIO_REGISTER) | (1ULL << _UFFDIO_UNREGISTER)), "api-negotiation");
    struct uffd_msg message;
    ERROR(syscall(SYS_read, fd, &message, sizeof(message)), EAGAIN, "empty-nonblocking-read");
    mark("USER_MODE_FLAGS_AND_API_STATE");
    void *page = mmap(NULL, 4096, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    check(page != MAP_FAILED, "uffd-range-map");
    struct uffdio_register registration = {
        .range = {.start = (uintptr_t)page, .len = 4096}, .mode = UFFDIO_REGISTER_MODE_MISSING,
    };
    check(ioctl(fd, UFFDIO_REGISTER, &registration) == 0 &&
          (registration.ioctls & (1ULL << _UFFDIO_COPY)), "missing-range-register");
    check(ioctl(fd, UFFDIO_UNREGISTER, &registration.range) == 0, "range-unregister");
    *(char *)page = 'u';
    check(close(fd) == 0 && *(char *)page == 'u' && munmap(page, 4096) == 0, "uffd-teardown");
    mark("RANGE_REGISTER_UNREGISTER_TEARDOWN"); done();
}

static void bpf_case(void) {
    begin("bpf");
    uint64_t zero = 0;
    ERROR(syscall(SYS_bpf, 0x7fff, BAD, 8), EFAULT, "attr-before-command");
    ERROR(syscall(SYS_bpf, 0x7fff, &zero, 8), EINVAL, "unsupported-command");
    ERROR(syscall(SYS_bpf, 0x7fff, BAD, 0), EINVAL, "zero-size-does-not-copy");
    ERROR(syscall(SYS_bpf, 0x7fff, BAD, 4097), E2BIG, "size-before-copy");
    mark("ATTRIBUTE_BEFORE_COMMAND");
    struct { uint32_t type, key_size, value_size, entries; } create = {BPF_MAP_TYPE_ARRAY, 4, 8, 2};
    int fd = syscall(SYS_bpf, BPF_MAP_CREATE, &create, sizeof(create));
    check(fd >= 0 && fcntl(fd, F_GETFD) == FD_CLOEXEC, "array-create-cloexec");
    struct { uint32_t fd, pad; uint64_t key, value, flags; } attr = {0};
    uint32_t key = 1; uint64_t value = ~0ULL;
    attr.fd = fd; attr.key = (uintptr_t)&key; attr.value = (uintptr_t)&value;
    check(syscall(SYS_bpf, BPF_MAP_LOOKUP_ELEM, &attr, sizeof(attr)) == 0 && value == 0,
          "array-initial-zero");
    value = UINT64_C(0x123456789abcdef0);
    check(syscall(SYS_bpf, BPF_MAP_UPDATE_ELEM, &attr, sizeof(attr)) == 0, "array-update");
    int alias = dup(fd); check(alias >= 0 && close(fd) == 0, "array-retained-alias");
    attr.fd = alias; value = 0;
    check(syscall(SYS_bpf, BPF_MAP_LOOKUP_ELEM, &attr, sizeof(attr)) == 0 &&
          value == UINT64_C(0x123456789abcdef0), "array-retained-value");
    key = 2;
    ERROR(syscall(SYS_bpf, BPF_MAP_LOOKUP_ELEM, &attr, sizeof(attr)), ENOENT, "array-key-outside-range");
    check(close(alias) == 0, "array-final-close");
    ERROR(syscall(SYS_bpf, BPF_MAP_LOOKUP_ELEM, &attr, sizeof(attr)), EBADF, "closed-map");
    mark("ARRAY_VALUE_FD_LIFETIME"); done();
}

static void perf_case(void) {
    begin("perf_event_open");
    ERROR(syscall(SYS_perf_event_open, BAD, 0, -1, -1, 1UL << 63), EINVAL, "flags-before-attr");
    ERROR(syscall(SYS_perf_event_open, BAD, 0, -1, -1, 0), EFAULT, "attr-size-copy");
    struct perf_event_attr attr = {.type = PERF_TYPE_SOFTWARE, .size = 1};
    ERROR(syscall(SYS_perf_event_open, &attr, 0, -1, -1, 0), E2BIG, "short-attr-size");
    check(attr.size >= PERF_ATTR_SIZE_VER0 && attr.size <= 4096, "size-feedback");
    mark("FLAGS_COPY_SIZE_FEEDBACK");
    memset(&attr, 0, sizeof(attr));
    attr.size = PERF_ATTR_SIZE_VER0; attr.type = PERF_TYPE_SOFTWARE; attr.config = PERF_COUNT_SW_TASK_CLOCK;
    attr.disabled = 1; attr.exclude_kernel = 1; attr.exclude_hv = 1;
    int fd = syscall(SYS_perf_event_open, &attr, 0, -1, -1, PERF_FLAG_FD_CLOEXEC);
    check(fd >= 0 && fcntl(fd, F_GETFD) == FD_CLOEXEC, "software-task-clock-create");
    uint64_t value = ~0ULL;
    check(read(fd, &value, sizeof(value)) == sizeof(value) && value == 0, "disabled-clock-zero");
    check(ioctl(fd, PERF_EVENT_IOC_ENABLE, 0) == 0, "enable-clock");
    volatile unsigned long work = 0;
    for (unsigned long i = 0; i < 1000000; ++i) work += i;
    (void)work;
    check(ioctl(fd, PERF_EVENT_IOC_DISABLE, 0) == 0 &&
          read(fd, &value, sizeof(value)) == sizeof(value) && value > 0, "enabled-clock-counts");
    check(ioctl(fd, PERF_EVENT_IOC_RESET, 0) == 0 &&
          read(fd, &value, sizeof(value)) == sizeof(value) && value == 0, "reset-disabled-counter");
    check(close(fd) == 0, "perf-close");
    mark("SOFTWARE_COUNTER_STATE_AND_TEARDOWN"); done();
}

int main(void) {
    seccomp_case(); userfault_case(); bpf_case(); perf_case();
    puts("THEKERNEL_SECURITY_BOUNDARY_DIFFERENTIAL_OK");
    return 0;
}
