/*
 * Differential coverage for the process/task-control ABI cells: prctl(2),
 * arch_prctl(2), iopl(2), setpgid(2), capset(2), clone3(2) and move_pages(2).
 *
 * Every assertion below must hold on both the reference Linux 7.2.3 guest and
 * TheKernel, so it sticks to errno precedence and byte-level results that no
 * configuration or hardware capability can change: no absolute PR_GET_AUXV
 * size (it depends on CONFIG_IA32_EMULATION), no speculation-control or TSC
 * state, and no XCOMP/CPUID mask values.
 */
#define _GNU_SOURCE

#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <poll.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/statfs.h>
#include <sys/stat.h>
#include <sys/ioctl.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <sys/utsname.h>
#include <unistd.h>

#ifndef SYS_prctl
#define SYS_prctl 157
#endif
#ifndef SYS_arch_prctl
#define SYS_arch_prctl 158
#endif
#ifndef SYS_iopl
#ifndef SYS_ioperm
#define SYS_ioperm 173
#endif
#define SYS_iopl 172
#endif
#ifndef SYS_setpgid
#define SYS_setpgid 109
#endif
#ifndef SYS_capget
#define SYS_capget 125
#endif
#ifndef SYS_capset
#define SYS_capset 126
#endif
#ifndef SYS_move_pages
#define SYS_move_pages 279
#endif
#ifndef SYS_clone3
#define SYS_clone3 435
#endif
#ifndef SYS_modify_ldt
#define SYS_modify_ldt 154
#endif

/* prctl options that older libc headers do not carry yet. */
#ifndef PR_GET_TIMING
#define PR_GET_TIMING 13
#endif
#ifndef PR_SET_TIMING
#define PR_SET_TIMING 14
#endif
#ifndef PR_GET_NAME
#define PR_GET_NAME 16
#endif
#ifndef PR_SET_NAME
#define PR_SET_NAME 15
#endif
#ifndef PR_GET_AUXV
#define PR_GET_AUXV 0x41555856
#endif
#ifndef PR_GET_CFI
#define PR_GET_CFI 80
#endif
#ifndef PR_SET_CFI
#define PR_SET_CFI 81
#endif
#ifndef PR_CFI_BRANCH_LANDING_PADS
#define PR_CFI_BRANCH_LANDING_PADS 0
#endif
#ifndef PR_TIMING_STATISTICAL
#define PR_TIMING_STATISTICAL 0
#endif
#ifndef PR_TIMER_CREATE_RESTORE_IDS
#define PR_TIMER_CREATE_RESTORE_IDS 77
#define PR_TIMER_CREATE_RESTORE_IDS_OFF 0
#define PR_TIMER_CREATE_RESTORE_IDS_ON 1
#define PR_TIMER_CREATE_RESTORE_IDS_GET 2
#endif

/* arch_prctl subcodes (asm/prctl.h). */
#define ARCH_SET_GS 0x1001
#define ARCH_SET_FS 0x1002
#define ARCH_GET_FS 0x1003
#define ARCH_GET_GS 0x1004

/* clone3(2) values. CLONE_NEWTIME sits in the low byte, which clone(2)
 * spends on the exit signal, so only clone3 can express it. */
#define CLONE_NEWTIME 0x00000080UL
#define CLONE_THREAD 0x00010000UL
#define CLONE_SIGHAND 0x00000800UL
#define CLONE_VM 0x00000100UL
#define CLONE_FS 0x00000200UL
#define CLONE_PARENT 0x00008000UL
#define CLONE_AUTOREAP (1UL << 34)
#define CLONE_NNP (1UL << 35)
#define CLONE_PIDFD_AUTOKILL (1UL << 36)
#define CLONE_PIDFD 0x00001000UL
/* include/uapi/linux/sched.h:42.  Above the 32-bit window clone(2) reads its
 * flags from (`lower_32_bits(clone_flags)`, kernel/fork.c:2880), so only
 * clone3(2) can ask for it. */
#define CLONE_EMPTY_MNTNS (1UL << 37)
/* include/uapi/linux/magic.h:107, the magic `nullfs_fs_fill_super()` installs
 * (fs/nullfs.c:18) and `simple_statfs()` reports as f_type. */
#define NULL_FS_MAGIC 0x4E554C4CUL

#define CAP_VERSION_3 0x20080522U
#define NR_MOVE_PAGES 279
#define BAD ((void *)(uintptr_t)1)

/* Above TASK_SIZE_MAX for both 4-level and 5-level paging, so the kernel has
 * to refuse the base without needing a probe of the CPU's paging mode. */
#define NON_USER_BASE 0x8000000000000000UL

static const char *active;
static int failures;

static void check(int ok, const char *stage) {
    if (!ok) {
        fprintf(stderr, "THEKERNEL_TASK_CONTROL_FAIL %s %s errno=%d (%s)\n",
                active, stage, errno, strerror(errno));
        failures++;
    }
}

#define ERROR(call, expected, stage) do { errno = 0; long r_ = (call); \
    check(r_ == -1 && errno == (expected), (stage)); } while (0)

static void begin(const char *name) {
    active = name;
    printf("THEKERNEL_ABI_CASE %s\n", name);
}

static void mark(const char *name) {
    printf("THEKERNEL_ABI_ASSERT %s %s pass\n", active, name);
}

static void done(void) {
    fflush(stdout);
    printf("THEKERNEL_ABI_RESULT %s pass\n", active);
}

/* The bytes `/proc/<pid>/stat` prints between its parentheses, or -1 when the
 * file cannot be read.  Linux formats that field in `do_task_stat()`
 * (`fs/proc/array.c`):
 *
 *	seq_puts(m, " (");
 *	proc_task_name(m, task, false);
 *	seq_puts(m, ") ");
 *
 * and with `escape = false` `proc_task_name()` ends in
 * `seq_printf(m, "%.64s", tcomm)`, so the field is the raw `task_struct::comm`
 * image: bytes that do not form UTF-8 are neither replaced nor dropped. */
static long stat_comm(const char *path, unsigned char *out, size_t capacity) {
    char buffer[512];
    int fd = open(path, O_RDONLY | O_CLOEXEC);
    if (fd < 0) {
        return -1;
    }
    ssize_t count = read(fd, buffer, sizeof(buffer) - 1);
    int saved_errno = errno;
    close(fd);
    errno = saved_errno;
    if (count <= 0) {
        return -1;
    }
    buffer[count] = '\0';
    const char *open_paren = strchr(buffer, '(');
    const char *close_paren = strrchr(buffer, ')');
    if (open_paren == NULL || close_paren == NULL || close_paren <= open_paren) {
        return -1;
    }
    size_t length = (size_t)(close_paren - open_paren - 1);
    if (length > capacity) {
        return -1;
    }
    memcpy(out, open_paren + 1, length);
    return (long)length;
}

/* Linux's task comm is a raw 16-byte array, so PR_SET_NAME must truncate at
 * fifteen bytes, keep bytes that are not valid UTF-8, and never fail on a
 * long name; PR_GET_NAME copies all sixteen bytes. */
static void prctl_name_case(void) {
    begin("prctl-name.raw-differential");
    char name[32];
    unsigned char got[16];
    static const unsigned char expected[16] = {
        'a', 'b', 'c', 'd', 'e', 'f', 'g', 'h',
        'i', 'j', 'k', 'l', 'm', 'n', 'o', 0,
    };
    static const unsigned char raw[16] = {
        0x80, 0xff, 0x41, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    };

    memset(name, 0, sizeof(name));
    memcpy(name, "abcdefghijklmnopqrst", 21);
    check(syscall(SYS_prctl, PR_SET_NAME, name, 0, 0, 0) == 0, "set-name");
    memset(got, 0xaa, sizeof(got));
    check(syscall(SYS_prctl, PR_GET_NAME, got, 0, 0, 0) == 0, "get-name");
    check(memcmp(got, expected, sizeof(got)) == 0, "name-truncated-at-fifteen-bytes");

    /* Bytes above 0x7f survive in both directions. */
    memset(name, 0, sizeof(name));
    name[0] = (char)0x80;
    name[1] = (char)0xff;
    name[2] = 'A';
    check(syscall(SYS_prctl, PR_SET_NAME, name, 0, 0, 0) == 0, "set-raw-name");
    memset(got, 0xaa, sizeof(got));
    check(syscall(SYS_prctl, PR_GET_NAME, got, 0, 0, 0) == 0, "get-raw-name");
    check(memcmp(got, raw, sizeof(got)) == 0, "name-keeps-non-utf8-bytes");

    ERROR(syscall(SYS_prctl, PR_GET_NAME, (void *)0, 0, 0, 0), EFAULT, "get-name-null");
    ERROR(syscall(SYS_prctl, PR_SET_NAME, (void *)0, 0, 0, 0), EFAULT, "set-name-null");
    mark("NAME_BYTES");

    /* A fifteen-byte name whose final byte starts a UTF-8 sequence is a legal
     * `comm`: PR_SET_NAME copies bytes, not characters.  `/proc/<pid>/stat`
     * does not escape the field, so it must come back as exactly those fifteen
     * bytes.  Rendering the name through a lossy UTF-8 conversion first would
     * instead produce fourteen 'a' bytes followed by U+FFFD, which is three
     * bytes long -- more than the fifteen that fit in the field. */
    static const unsigned char partial[16] = {
        'a', 'a', 'a', 'a', 'a', 'a', 'a', 'a',
        'a', 'a', 'a', 'a', 'a', 'a', 0xc3, 0,
    };
    unsigned char comm[64];
    memset(name, 0, sizeof(name));
    memcpy(name, partial, 15);
    check(syscall(SYS_prctl, PR_SET_NAME, name, 0, 0, 0) == 0, "set-partial-utf8-name");
    memset(comm, 0xaa, sizeof(comm));
    long comm_length = stat_comm("/proc/self/stat", comm, sizeof(comm));
    check(comm_length == 15, "stat-comm-length");
    check(comm_length == 15 && memcmp(comm, partial, 15) == 0,
          "stat-comm-keeps-partial-utf8-bytes");
    mark("STAT_COMM_RAW_BYTES");
    done();
}

/* PR_GET_TIMING takes no arguments and never validates them; PR_SET_TIMING
 * accepts only the statistical mode, which is the only mode Linux has. */
static void prctl_timing_case(void) {
    begin("prctl-timing.raw-differential");
    check(syscall(SYS_prctl, PR_GET_TIMING, 0xdeadUL, 0xbeefUL, 1UL, 2UL) ==
              PR_TIMING_STATISTICAL, "get-timing-ignores-arguments");
    ERROR(syscall(SYS_prctl, PR_SET_TIMING, 1, 0, 0, 0), EINVAL, "set-timing-nonzero");
    check(syscall(SYS_prctl, PR_SET_TIMING, PR_TIMING_STATISTICAL, 0, 0, 0) == 0,
          "set-timing-statistical");
    ERROR(syscall(SYS_prctl, 0x7fffffff, 0, 0, 0, 0), EINVAL, "unknown-option");
    mark("TIMING");
    done();
}

/* PR_GET_AUXV reports the size of the saved auxiliary vector rather than the
 * number of bytes it copied, so a zero-length request is a size probe and a
 * short buffer truncates the copy without failing. The absolute size depends
 * on CONFIG_IA32_EMULATION, so only these invariants are asserted. */
static void prctl_auxv_case(void) {
    unsigned char small[8];
    unsigned char large[256];
    long full;

    begin("prctl-auxv.raw-differential");
    memset(small, 0, sizeof(small));
    memset(large, 0, sizeof(large));
    full = syscall(SYS_prctl, PR_GET_AUXV, small, sizeof(small), 0, 0);
    check(full > 0 && full % 8 == 0, "reports-full-size");
    check(syscall(SYS_prctl, PR_GET_AUXV, (void *)0, 0, 0, 0) == full, "size-probe");
    check(syscall(SYS_prctl, PR_GET_AUXV, large, sizeof(large), 0, 0) == full,
          "same-count-for-large-buffer");
    check(memcmp(small, large, sizeof(small)) == 0, "short-copy-is-a-prefix");
    check(syscall(SYS_prctl, PR_GET_AUXV, large, 0, 0, 0) == full, "zero-length-still-reports");
    ERROR(syscall(SYS_prctl, PR_GET_AUXV, small, sizeof(small), 1, 0), EINVAL, "arg4-rejected");
    ERROR(syscall(SYS_prctl, PR_GET_AUXV, small, sizeof(small), 0, 1), EINVAL, "arg5-rejected");
    ERROR(syscall(SYS_prctl, PR_GET_AUXV, (void *)0, sizeof(small), 0, 0), EFAULT,
          "bad-pointer");
    mark("AUXV");
    done();
}

/* The CRIU timer-restore mode is a per-thread-group bit that only
 * timer_create(2) consumes: OFF and ON report success, GET reports the bit
 * itself rather than a copy of the request, and the tail arguments are
 * rejected before the command is examined. */
static void prctl_timer_restore_ids_case(void) {
    begin("prctl-timer-restore-ids.raw-differential");
    check(syscall(SYS_prctl, PR_TIMER_CREATE_RESTORE_IDS, PR_TIMER_CREATE_RESTORE_IDS_GET, 0,
                  0, 0) == 0, "get-default-off");
    ERROR(syscall(SYS_prctl, PR_TIMER_CREATE_RESTORE_IDS, PR_TIMER_CREATE_RESTORE_IDS_GET, 1, 0,
                  0), EINVAL, "get-rejects-arg3");
    check(syscall(SYS_prctl, PR_TIMER_CREATE_RESTORE_IDS, PR_TIMER_CREATE_RESTORE_IDS_ON, 0, 0,
                  0) == 0, "set-on");
    check(syscall(SYS_prctl, PR_TIMER_CREATE_RESTORE_IDS, PR_TIMER_CREATE_RESTORE_IDS_GET, 0, 0,
                  0) == 1, "get-reports-bit");
    check(syscall(SYS_prctl, PR_TIMER_CREATE_RESTORE_IDS, PR_TIMER_CREATE_RESTORE_IDS_OFF, 0, 0,
                  0) == 0, "set-off");
    check(syscall(SYS_prctl, PR_TIMER_CREATE_RESTORE_IDS, PR_TIMER_CREATE_RESTORE_IDS_GET, 0, 0,
                  0) == 0, "get-after-off");
    ERROR(syscall(SYS_prctl, PR_TIMER_CREATE_RESTORE_IDS, 3, 0, 0, 0), EINVAL, "unknown-command");
    mark("RESTORE_IDS");
    done();
}

/* The x86 control-flow-integrity hooks are weak and return -EINVAL, so every
 * PR_GET_CFI/PR_SET_CFI request fails the same way: an unknown state selector
 * is rejected before the arch hook, and a known one reaches a hook that
 * cannot report a state. */
static void prctl_cfi_case(void) {
    begin("prctl-cfi.raw-differential");
    unsigned long state = 0;
    ERROR(syscall(SYS_prctl, PR_GET_CFI, PR_CFI_BRANCH_LANDING_PADS, &state, 0, 0),
          EINVAL, "get-cfi-weak-hook");
    ERROR(syscall(SYS_prctl, PR_GET_CFI, PR_CFI_BRANCH_LANDING_PADS + 1, &state, 0, 0),
          EINVAL, "get-cfi-unknown-selector");
    ERROR(syscall(SYS_prctl, PR_GET_CFI, PR_CFI_BRANCH_LANDING_PADS, &state, 1, 0),
          EINVAL, "get-cfi-nonzero-arg4");
    ERROR(syscall(SYS_prctl, PR_SET_CFI, PR_CFI_BRANCH_LANDING_PADS, 0, 0, 0),
          EINVAL, "set-cfi-weak-hook");
    ERROR(syscall(SYS_prctl, PR_SET_CFI, PR_CFI_BRANCH_LANDING_PADS, 0, 0, 1),
          EINVAL, "set-cfi-nonzero-arg5");
    mark("CFI");
    done();
}

/* arch_prctl rejects a segment base at or above TASK_SIZE_MAX before it
 * touches the descriptor, so the loaded base is unchanged afterwards. */
static void arch_prctl_case(void) {
    static const uint64_t gs_word = UINT64_C(0x1020304050607080);
    begin("arch_prctl.raw-differential");
    unsigned long before = 0;
    unsigned long after = 0;
    check(syscall(SYS_arch_prctl, ARCH_GET_FS, &before) == 0, "get-fs");
    ERROR(syscall(SYS_arch_prctl, ARCH_SET_FS, NON_USER_BASE), EPERM, "set-fs-high");
    ERROR(syscall(SYS_arch_prctl, ARCH_SET_GS, NON_USER_BASE), EPERM, "set-gs-high");
    check(syscall(SYS_arch_prctl, ARCH_GET_FS, &after) == 0 && after == before,
          "rejected-base-not-applied");
    unsigned long saved_gs = 0;
    check(syscall(SYS_arch_prctl, ARCH_GET_GS, &saved_gs) == 0, "get-gs");
    ERROR(syscall(SYS_arch_prctl, ARCH_GET_FS, (void *)0), EFAULT, "get-fs-null");
    ERROR(syscall(SYS_arch_prctl, 0x7fff, 0), EINVAL, "unknown-arch-code");
    mark("SEGMENT_BASE_EPERM");

    /* The zero-selector path must still preserve a nonzero user base in
     * hardware as well as the saved image. A later user MOV to a nonzero
     * selector changes the live base without writing an arch_prctl value. */
    check(syscall(SYS_arch_prctl, ARCH_SET_GS, &gs_word) == 0, "set-gs");
    check(syscall(SYS_sched_yield) == 0, "return-with-null-gs-selector");
    uint16_t selector;
    uint64_t word;
    __asm__ volatile("mov %%gs, %0" : "=r"(selector));
    __asm__ volatile("movq %%gs:0, %0" : "=r"(word) : : "memory");
    check(selector == 0 && word == gs_word, "null-gs-keeps-live-base");
    check(syscall(SYS_arch_prctl, ARCH_GET_GS, &after) == 0 &&
          after == (uintptr_t)&gs_word, "null-gs-keeps-saved-base");

    uint16_t flat;
    __asm__ volatile("mov %%ss, %0; mov %0, %%gs" : "=r"(flat) : : "memory");
    check(syscall(SYS_arch_prctl, ARCH_GET_GS, &after) == 0 && after == 0,
          "non-null-gs-captures-live-base");
    __asm__ volatile("mov %%gs, %0" : "=r"(selector));
    check(flat != 0 && selector == flat, "non-null-gs-keeps-selector");
    __asm__ volatile("mov %0, %%gs" : : "r"((uint16_t)0) : "memory");
    check(syscall(SYS_arch_prctl, ARCH_SET_GS, saved_gs) == 0, "restore-gs");
    done();
}

/* Only levels above 3 are invalid, and lowering the level needs no
 * capability: level 0 is always already in effect for a fresh process. */
static void iopl_case(void) {
    begin("iopl.raw-differential");
    ERROR(syscall(SYS_iopl, 4), EINVAL, "level-above-three");
    check(syscall(SYS_iopl, 0) == 0, "lower-to-zero-without-capability");
    errno = 0;
    long raised = syscall(SYS_iopl, 3);
    check(raised == 0 || (raised == -1 && errno == EPERM), "raise-or-eperm");
    check(syscall(SYS_iopl, 0) == 0, "lower-after-raise");
    check(syscall(SYS_iopl, 3) == raised, "raise-is-stable");
    (void)syscall(SYS_iopl, 0);
    mark("LEVEL_AND_LOWERING");
    done();
}


/* ksys_ioperm() decides the range before it considers capability
 * (arch/x86/kernel/ioport.c:73-81).  `from + num <= from` is true both for a
 * zero length and for a range whose end wraps, and
 * `from + num > IO_BITMAP_BITS` rejects anything past port 65535, so the
 * comparisons are on the full unsigned long and not on a truncated port. */
static void ioperm_case(void) {
    begin("ioperm.raw-differential");
    ERROR(syscall(SYS_ioperm, 0, 0, 1), EINVAL, "zero-length");
    ERROR(syscall(SYS_ioperm, 65536, 1, 1), EINVAL, "beyond-last-port");
    ERROR(syscall(SYS_ioperm, ~0UL, 1, 1), EINVAL, "range-wrap");
    mark("RANGE_VALIDATION_IS_UNSIGNED");

    /* Dropping a range that was never granted returns before a bitmap is
     * allocated; granting and revoking reach the bitmap. */
    check(syscall(SYS_ioperm, 0, 8, 0) == 0, "drop-without-bitmap");
    check(syscall(SYS_ioperm, 0, 65536, 1) == 0, "whole-bitmap");
    check(syscall(SYS_ioperm, 65535, 1, 1) == 0, "last-port");
    check(syscall(SYS_ioperm, 65535, 1, 0) == 0, "drop-last-port");
    mark("GRANT_AND_REVOKE");
    done();
}

struct cap_header_wire {
    uint32_t version;
    int32_t pid;
};

struct cap_data_wire {
    uint32_t effective;
    uint32_t permitted;
    uint32_t inheritable;
};

/* capset(2) may only affect the caller, and Linux decides that from the
 * header pid before it copies the data array: a foreign pid reports EPERM
 * even with an unreadable data pointer, while an accepted pid copies and
 * reports EFAULT. An unknown version is rewritten to the current one. */
static void capset_case(void) {
    begin("capset.raw-differential");
    struct cap_header_wire header;
    struct cap_data_wire data[2];

    memset(data, 0, sizeof(data));
    header.version = CAP_VERSION_3;
    header.pid = 0;
    check(syscall(SYS_capget, &header, data) == 0, "capget");
    check(syscall(SYS_capset, &header, data) == 0, "capset-own-pid-zero");
    header.pid = (int32_t)getpid();
    check(syscall(SYS_capset, &header, data) == 0, "capset-visible-own-pid");

    header.pid = (int32_t)getpid() + 4242;
    ERROR(syscall(SYS_capset, &header, (void *)0), EPERM, "foreign-pid-before-copy");
    header.pid = 0;
    ERROR(syscall(SYS_capset, &header, (void *)0), EFAULT, "copy-for-own-pid");

    header.version = 0xdeadbeefU;
    ERROR(syscall(SYS_capset, &header, data), EINVAL, "unknown-version");
    check(header.version == CAP_VERSION_3, "version-rewritten");
    mark("PID_BEFORE_COPY");

    long page = sysconf(_SC_PAGESIZE);
    check(page > 0, "capset-page-size");
    unsigned char *region = mmap(NULL, (size_t)page * 2, PROT_READ | PROT_WRITE,
                                 MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    check(region != MAP_FAILED, "capset-header-map");
    check(mprotect(region + page, (size_t)page, PROT_NONE) == 0, "capset-pid-guard");
    uint32_t *version = (uint32_t *)(void *)(region + page - sizeof(uint32_t));
    *version = 0;
    ERROR(syscall(SYS_capset, version, (void *)0), EINVAL, "capset-version-before-pid-data");
    check(*version == CAP_VERSION_3, "capset-version-only-rewritten");
    ERROR(syscall(SYS_capset, version, (void *)0), EFAULT, "capset-required-pid-fault");
    *version = 0;
    check(mprotect(region, (size_t)page, PROT_READ) == 0, "capset-version-readonly");
    ERROR(syscall(SYS_capset, version, data), EFAULT, "capset-version-write-fault");
    check(*version == 0, "capset-failed-version-write-unchanged");
    ERROR(syscall(SYS_capset, region + page, data), EFAULT, "capset-version-read-fault");
    check(mprotect(region, (size_t)page, PROT_READ | PROT_WRITE) == 0,
          "capset-header-writable");
    struct cap_header_wire *full = (struct cap_header_wire *)(void *)(
        region + page - sizeof(struct cap_header_wire));
    full->version = CAP_VERSION_3;
    full->pid = 0;
    check(mprotect(region, (size_t)page, PROT_READ) == 0, "capset-full-header-readonly");
    check(syscall(SYS_capset, full, data) == 0, "capset-known-header-needs-no-write");
    check(munmap(region, (size_t)page * 2) == 0, "capset-header-unmap");
    mark("VERSION_ONLY_HEADER_BOUNDARY");
    done();
}

/* Linux resolves and authorises the target before it looks at nr_pages, then
 * accepts an empty request without touching the page arrays. */
static void move_pages_case(void) {
    begin("move_pages.raw-differential");
    check(syscall(NR_MOVE_PAGES, getpid(), 0, (void *)0, (void *)0, (void *)0, 0) == 0,
          "empty-request");
    check(syscall(NR_MOVE_PAGES, getpid(), 0, BAD, BAD, BAD, 0) == 0,
          "empty-request-ignores-arrays");
    ERROR(syscall(NR_MOVE_PAGES, getpid(), 0, (void *)0, (void *)0, (void *)0, ~0UL),
          EINVAL, "invalid-flags");
    mark("EMPTY_REQUEST_AND_FLAGS");

    /* A null `nodes` array selects `do_pages_stat()`, which fills one status
     * per page.  `do_pages_stat_array()` separates the two ways a page can
     * have no node (mm/migrate.c:2447-2481): `vma_lookup()` finding no VMA
     * leaves the status at -EFAULT, while a VMA whose folio
     * `folio_walk_start()` cannot resolve sets -ENOENT.  A PROT_NONE mapping
     * and a page that has never been faulted in both take the second path,
     * and a faulted page reports its node. */
    long page = sysconf(_SC_PAGESIZE);
    char *region = mmap((void *)0, (size_t)page * 4, PROT_READ | PROT_WRITE,
                        MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    check(region != MAP_FAILED, "stat-mmap");
    char *touched = region + page;
    char *protnone = region + page * 2;
    touched[0] = 1;
    check(mprotect(protnone, (size_t)page, PROT_NONE) == 0, "stat-mprotect");
    check(munmap(region + page * 3, (size_t)page) == 0, "stat-munmap");
    void *pages[4] = { region, touched, protnone, region + page * 3 };
    int stats[4] = { 12345, 12345, 12345, 12345 };
    check(syscall(NR_MOVE_PAGES, getpid(), 4, pages, (void *)0, stats, 0) == 0,
          "stat-request");
    check(stats[0] == -ENOENT, "stat-untouched-enoent");
    check(stats[1] >= 0, "stat-touched-reports-node");
    check(stats[2] == -ENOENT, "stat-prot-none-enoent");
    check(stats[3] == -EFAULT, "stat-hole-efault");
    mark("STAT_NODE_VERDICTS");
    done();
}

/* setpgid(2) is complete here: a child may join its own group, its parent may
 * move it into a group before exec, and after exec the parent's request is
 * refused with EACCES and must leave the group untouched. */
static int wait_child(pid_t child, int *status, const char *stage) {
    pid_t got = waitpid(child, status, 0);
    check(got == child, stage);
    return got == child ? 0 : 1;
}

static void setpgid_case(void) {
    begin("setpgid.raw-differential");
    int ready[2];
    int status = 0;
    pid_t child;

    check(pipe(ready) == 0, "pipe");
    child = fork();
    if (child == 0) {
        (void)close(ready[0]);
        if (setpgid(0, 0) != 0) _exit(1);
        if (getpgid(0) != getpid()) _exit(2);
        ssize_t wrote = write(ready[1], "x", 1);
        _exit(wrote == 1 ? 0 : 3);
    }
    check(child > 0, "fork");
    (void)close(ready[1]);
    char byte = 0;
    check(read(ready[0], &byte, 1) == 1, "child-group-ready");
    (void)close(ready[0]);
    check(getpgid((pid_t)child) == (pid_t)child, "child-joined-own-group");
    if (wait_child((pid_t)child, &status, "wait-child-group") != 0) {
        return;
    }
    check(WIFEXITED(status) && WEXITSTATUS(status) == 0, "child-group-status");
    mark("CHILD_OWN_GROUP");

    check(pipe(ready) == 0, "exec-pipe");
    child = fork();
    if (child == 0) {
        char fd[16];
        (void)close(ready[0]);
        snprintf(fd, sizeof(fd), "%d", ready[1]);
        execl("/proc/self/exe", "task-control-differential", "--setpgid-stage", fd,
              (char *)NULL);
        _exit(1);
    }
    check(child > 0, "exec-fork");
    (void)close(ready[1]);
    check(read(ready[0], &byte, 1) == 1, "exec-committed");
    (void)close(ready[0]);
    ERROR(syscall(SYS_setpgid, (pid_t)child, (pid_t)child), EACCES, "after-exec-eacces");
    check(getpgid((pid_t)child) == getpgrp(), "group-unchanged-after-eacces");
    check(kill((pid_t)child, SIGKILL) == 0, "kill-exec-child");
    if (wait_child((pid_t)child, &status, "wait-exec-child") != 0) {
        return;
    }
    check(WIFSIGNALED(status) && WTERMSIG(status) == SIGKILL, "exec-child-killed");
    mark("EXEC_EACCES");
    done();
}

struct user_desc_wire {
    uint32_t entry_number;
    uint32_t base_addr;
    uint32_t limit;
    uint32_t flags;
};

/* modify_ldt(2) is the one x86-64 system call whose wrapper ends in
 * `return (unsigned int)ret;`, so a failure reaches user space zero-extended
 * in the low 32 bits of %rax. libc reads that word as a successful positive
 * result: it leaves errno untouched and returns the value, and a caller that
 * tests `ret == -1` never notices the failure. */
#define MLDT_ERROR(call, expected, stage) do { errno = 0; long r_ = (call); \
    check(r_ == (long)(unsigned int)(-(expected)) && errno == 0, (stage)); } while (0)

static long modify_ldt_desc(int func, uint32_t entry, uint32_t base, uint32_t limit,
                            uint32_t flags) {
    struct user_desc_wire desc;
    memset(&desc, 0, sizeof(desc));
    desc.entry_number = entry;
    desc.base_addr = base;
    desc.limit = limit;
    desc.flags = flags;
    errno = 0;
    return syscall(SYS_modify_ldt, func, &desc, sizeof(desc));
}

/* A fresh process has no LDT, so reading one reports an empty table without
 * touching the destination; the default LDT is 128 zero bytes and the count is
 * clamped; a stored descriptor is the fill_ldt() encoding of the request, with
 * CONFIG_X86_16BIT deciding that seg_32bit clear is stored rather than
 * rejected. */
static void modify_ldt_case(void) {
    static const unsigned char sixteen_bit[8] = {
        0xff, 0xff, 0x00, 0x10, 0x00, 0xf1, 0x00, 0x00,
    };
    static const unsigned char absent_code[8] = {
        0x21, 0x43, 0x00, 0x30, 0x00, 0x7f, 0x00, 0x00,
    };
    unsigned char data[256];
    int nonzero = 0;
    unsigned i;

    begin("modify_ldt.raw-differential");
    check(syscall(SYS_modify_ldt, 0, (void *)0, 16) == 0, "read-without-ldt");

    memset(data, 0xaa, sizeof(data));
    check(syscall(SYS_modify_ldt, 2, data, sizeof(data)) == 128, "default-ldt-count");
    for (i = 0; i < 128; i++) {
        if (data[i] != 0) nonzero = 1;
    }
    check(nonzero == 0, "default-ldt-zero-filled");
    check(data[128] == 0xaa, "default-ldt-clamped-to-128");
    MLDT_ERROR(syscall(SYS_modify_ldt, 2, (void *)0, 16), EFAULT, "default-ldt-null");
    mark("DEFAULT_LDT");

    MLDT_ERROR(syscall(SYS_modify_ldt, 3, data, sizeof(data)), ENOSYS, "unknown-function");
    MLDT_ERROR(syscall(SYS_modify_ldt, 0x12, data, sizeof(data)), ENOSYS, "no-function-0x12");
    MLDT_ERROR(syscall(SYS_modify_ldt, 1, data, 8), EINVAL, "short-descriptor");

    /* contents = 0, read_exec_only = 1: a present 16-bit data segment.
     * seg_32bit is clear, which the old mode stores with DB clear. */
    check(modify_ldt_desc(1, 1, 0x1000, 0xffff, 1u << 3) == 0, "old-mode-16bit-data");
    memset(data, 0xaa, sizeof(data));
    check(syscall(SYS_modify_ldt, 0, data, sizeof(data)) == 256, "read-back-count");
    check(memcmp(data + 8, sixteen_bit, sizeof(sixteen_bit)) == 0,
          "sixteen-bit-entry-encoding");

    /* contents = 3 is a code segment: the old mode rejects it outright, and
     * the new mode needs it marked not-present. */
    check(modify_ldt_desc(0x11, 2, 0x2000, 0x1234, 3u << 1) ==
              (long)(unsigned int)-EINVAL, "contents-three-needs-absent");
    check(modify_ldt_desc(0x11, 3, 0x3000, 0x4321, (3u << 1) | (1u << 5)) == 0,
          "new-mode-absent-code");
    memset(data, 0xaa, sizeof(data));
    check(syscall(SYS_modify_ldt, 0, data, 64) == 64, "read-back-short-count");
    check(memcmp(data + 24, absent_code, sizeof(absent_code)) == 0,
          "absent-code-entry-encoding");
    MLDT_ERROR(modify_ldt_desc(1, 8192, 0x1000, 0xffff, 1u << 3), EINVAL,
               "entry-out-of-range");
    mark("WRITE_RULES");
    done();
}

struct clone_args_wire {
    uint64_t flags;
    uint64_t pidfd;
    uint64_t child_tid;
    uint64_t parent_tid;
    uint64_t exit_signal;
    uint64_t stack;
    uint64_t stack_size;
    uint64_t tls;
    uint64_t set_tid;
    uint64_t set_tid_size;
    uint64_t cgroup;
};

static long clone3_call(struct clone_args_wire *args, unsigned long size) {
    errno = 0;
    return syscall(SYS_clone3, args, size);
}

/* What a `CLONE_EMPTY_MNTNS` child is born into.
 *
 * `kernel_clone()` turns the flag into CLONE_NEWNS before `copy_process()`
 * validates anything (kernel/fork.c:2703-2711), `copy_fs()` has already given
 * the child its own fs_struct when `copy_namespaces()` runs
 * (kernel/fork.c:2280,2292), and `copy_mnt_ns()` then clones only the
 * namespace root -- the immutable nullfs (fs/namespace.c:6185-6212) -- rather
 * than copying the tree, re-pointing the child's fs->root and fs->pwd at that
 * clone (fs/namespace.c:4279-4291).
 *
 * So the child's "/" is the cloned nullfs: reachable, a directory, reporting
 * NULL_FS_MAGIC, with pwd reset to it -- and every path that lived on a
 * submount of the parent's namespace (the whole rootfs, /proc) is -ENOENT.  A
 * clone that merely copied the parent's tree would still report the rootfs
 * magic and still resolve those paths.
 *
 * One bit per observation, so the parent can assert each group separately:
 *   2  "/" resolves and its statfs() magic is NULL_FS_MAGIC
 *   4  "/" opens as a directory, so the cloned root mount is usable
 *   8  getcwd() is "/"
 *   16 a path that exists in the parent namespace is -ENOENT
 *   32 /proc/uptime, a submount of the parent namespace, is -ENOENT
 * 16 and 32 are only set when the path really was reachable before the clone,
 * so a missing probe target can never be mistaken for a namespace that dropped
 * it. */
/* A diagnostic, never an assertion: the records this case registers are the
 * ASSERT tokens the parent prints, so an observation that fails here still has
 * to fail through them.  stderr is a descriptor, not a path, so this works from
 * inside an empty mount namespace. */
static void probe_note(const char *what, int error) {
    fprintf(stderr, "THEKERNEL_EMPTY_MNTNS_PROBE %s errno=%d (%s)\n", what, error,
            strerror(error));
}

/* The child is already inside the empty namespace when this runs, so whether
 * the two probe targets were reachable has to be answered by the parent and
 * passed down: asking again here would report every namespace as having
 * dropped paths that were never visible to the child. */
static int empty_namespace_observations(const char *rootfs_path, int rootfs_was_reachable,
                                        int proc_was_reachable) {
    int observed = 0;
    struct statfs root_fs;
    char cwd[8];
    int fd;

    errno = 0;
    if (statfs("/", &root_fs) == 0) {
        if ((unsigned long)root_fs.f_type == NULL_FS_MAGIC) {
            observed |= 2;
        } else {
            fprintf(stderr, "THEKERNEL_EMPTY_MNTNS_PROBE statfs-root magic=0x%lx\n",
                    (unsigned long)root_fs.f_type);
        }
    } else {
        probe_note("statfs-root", errno);
    }
    errno = 0;
    fd = open("/", O_RDONLY | O_DIRECTORY);
    if (fd >= 0) {
        observed |= 4;
        close(fd);
    } else {
        probe_note("open-root", errno);
    }
    errno = 0;
    if (getcwd(cwd, sizeof(cwd)) != NULL && strcmp(cwd, "/") == 0) {
        observed |= 8;
    } else {
        probe_note("getcwd", errno);
    }
    errno = 0;
    if (rootfs_was_reachable && access(rootfs_path, F_OK) == -1 && errno == ENOENT) {
        observed |= 16;
    } else if (rootfs_was_reachable) {
        probe_note("rootfs-still-reachable", errno);
    }
    errno = 0;
    if (proc_was_reachable && access("/proc/uptime", F_OK) == -1 && errno == ENOENT) {
        observed |= 32;
    } else if (proc_was_reachable) {
        probe_note("proc-still-reachable", errno);
    }
    if (!rootfs_was_reachable) {
        probe_note("rootfs-probe-absent", ENOENT);
    }
    if (!proc_was_reachable) {
        probe_note("proc-probe-absent", ENOENT);
    }
    return observed;
}

/* clone3 refuses sizes below the known prefix, an untruncated exit signal in
 * the flag word, deprecated CLONE_DETACHED, and the autoreap combinations
 * that copy_process() rejects. CLONE_NEWTIME is a flag clone3 alone can
 * express, and a child created with it is an ordinary waitable child. */
static void clone3_case(void) {
    begin("clone3.raw-differential");
    struct clone_args_wire args;
    int status = 0;

    memset(&args, 0, sizeof(args));
    args.flags = CLONE_THREAD;
    check(clone3_call(&args, 0) == -1 && errno == EINVAL, "zero-size");
    check(clone3_call(&args, 63) == -1 && errno == EINVAL, "undersized");
    check(clone3_call(&args, sizeof(args)) == -1 && errno == EINVAL, "thread-needs-vm-and-sighand");

    args.flags = 1;
    check(clone3_call(&args, sizeof(args)) == -1 && errno == EINVAL, "exit-signal-in-flags");
    args.flags = 0x00400000UL;
    check(clone3_call(&args, sizeof(args)) == -1 && errno == EINVAL, "clone-detached");

    args.flags = CLONE_AUTOREAP | CLONE_THREAD | CLONE_VM | CLONE_SIGHAND;
    check(clone3_call(&args, sizeof(args)) == -1 && errno == EINVAL, "autoreap-needs-no-thread");
    args.flags = CLONE_AUTOREAP;
    args.exit_signal = 17;
    check(clone3_call(&args, sizeof(args)) == -1 && errno == EINVAL, "autoreap-needs-no-signal");
    args.flags = CLONE_AUTOREAP | CLONE_PARENT;
    args.exit_signal = 0;
    check(clone3_call(&args, sizeof(args)) == -1 && errno == EINVAL, "autoreap-needs-no-parent");
    mark("FLAG_ADMISSION");

    args.flags = CLONE_NEWTIME;
    args.exit_signal = 17;
    fflush(stdout);
    long child = clone3_call(&args, sizeof(args));
    if (child == 0) {
        _exit(0);
    }
    if (child < 0) {
        /* A guest without CAP_SYS_ADMIN cannot create a time namespace. Both
         * kernels must then refuse the request as EPERM, not as EINVAL: the
         * flag itself is admitted either way. */
        check(errno == EPERM, "newtime-without-capability");
    } else {
        check(waitpid((pid_t)child, &status, 0) == (pid_t)child && WIFEXITED(status) &&
                  WEXITSTATUS(status) == 0, "newtime-child-exits");
    }
    mark("NEWTIME");

    /* CLONE_AUTOREAP children are reaped as they exit: nothing is left for
     * wait(2), so the parent sees ECHILD rather than a status. */
    args.flags = CLONE_AUTOREAP;
    args.exit_signal = 0;
    fflush(stdout);
    child = clone3_call(&args, sizeof(args));
    if (child == 0) {
        _exit(0);
    }
    check(child > 0, "autoreap-child");
    if (child > 0) {
        errno = 0;
        check(waitpid((pid_t)child, &status, 0) == -1 && errno == ECHILD,
              "autoreap-child-not-waitable");
    }
    mark("AUTOREAP");

    long parent_nnp = syscall(SYS_prctl, 39, 0UL, 0UL, 0UL, 0UL);
    check(parent_nnp == 0 || parent_nnp == 1, "parent-nnp-query");
    args.flags = CLONE_NNP | CLONE_THREAD | CLONE_VM | CLONE_SIGHAND;
    args.exit_signal = 0;
    ERROR(clone3_call(&args, sizeof(args)), EINVAL, "nnp-rejects-thread");
    for (unsigned newuser = 0; newuser < 2; ++newuser) {
        args.flags = CLONE_NNP | (newuser ? 0x10000000UL : 0);
        args.exit_signal = SIGCHLD;
        fflush(stdout);
        child = clone3_call(&args, sizeof(args));
        if (child == 0) {
            if (syscall(SYS_prctl, 39, 0UL, 0UL, 0UL, 0UL) != 1) _exit(20);
            if (syscall(SYS_prctl, 38, 0UL, 0UL, 0UL, 0UL) != -1 || errno != EINVAL) _exit(21);
            _exit(0);
        }
        check(child > 0, "clone-nnp-child-including-newuser");
        if (child > 0) check(waitpid((pid_t)child, &status, 0) == child &&
                              WIFEXITED(status) && WEXITSTATUS(status) == 0,
                              "child-nnp-set-and-monotonic");
        check(syscall(SYS_prctl, 39, 0UL, 0UL, 0UL, 0UL) == parent_nnp,
              "nnp-does-not-change-parent");
    }
    mark("NNP_CHILD_ONLY_MONOTONIC");

    args.flags = CLONE_PIDFD_AUTOKILL | CLONE_NNP | CLONE_AUTOREAP;
    args.exit_signal = 0;
    ERROR(clone3_call(&args, sizeof(args)), EINVAL, "autokill-needs-pidfd");
    args.flags = CLONE_PIDFD_AUTOKILL | CLONE_NNP | CLONE_PIDFD;
    ERROR(clone3_call(&args, sizeof(args)), EINVAL, "autokill-needs-autoreap");
    int ready[2], hold[2];
    int pipes_ok = pipe(ready) == 0 && pipe(hold) == 0;
    check(pipes_ok, "autokill-pipes");
    if (pipes_ok) {
        int killer = -1;
        args.flags = CLONE_PIDFD_AUTOKILL | CLONE_PIDFD | CLONE_AUTOREAP | CLONE_NNP;
        args.pidfd = (uint64_t)(uintptr_t)&killer;
        fflush(stdout);
        child = clone3_call(&args, sizeof(args));
        if (child == 0) {
            close(ready[0]); close(hold[1]);
            char byte = 'R';
            if (write(ready[1], &byte, 1) != 1) _exit(30);
            /* Parent retains hold[1] until after final-pidfd close. The
             * child cannot exit voluntarily while this blocking read waits. */
            (void)read(hold[0], &byte, 1);
            _exit(31);
        }
        close(ready[1]); close(hold[0]);
        check(child > 0 && killer >= 0, "autokill-published-pidfd");
        if (child > 0 && killer >= 0) {
            char byte = 0;
            check(read(ready[0], &byte, 1) == 1 && byte == 'R', "autokill-child-running");
            check(fcntl(killer, F_GETFD) == FD_CLOEXEC, "autokill-cloexec");
            check(fcntl(killer, F_GETFL) == (O_RDWR | O_TRUNC), "autokill-status-flags");
            int duplicate = dup(killer);
            int watcher = (int)syscall(434, child, 0); /* independent, non-autokill pidfd */
            check(duplicate >= 0 && watcher >= 0, "autokill-duplicate-and-watcher");
            if (duplicate >= 0 && watcher >= 0) {
                struct pollfd watched = { .fd = watcher, .events = POLLIN };
                check(close(killer) == 0 && poll(&watched, 1, 0) == 0,
                      "nonfinal-pidfd-close-does-not-kill");
                killer = -1;
                check(close(duplicate) == 0, "final-autokill-close");
                duplicate = -1;
                check(poll(&watched, 1, 5000) == 1 && (watched.revents & POLLIN),
                      "final-pidfd-close-exits-child");
                errno = 0;
                check(waitpid((pid_t)child, &status, 0) == -1 && errno == ECHILD,
                      "autokill-child-autoreaped");
            }
            if (duplicate >= 0) close(duplicate);
            if (killer >= 0) close(killer);
            if (watcher >= 0) close(watcher);
        }
        close(ready[0]); close(hold[1]);
    }
    args.pidfd = 1;
    ERROR(clone3_call(&args, sizeof(args)), EFAULT, "autokill-publication-fault");
    args.pidfd = 0;
    mark("PIDFD_AUTOKILL_FINAL_OFD");

    /* CLONE_EMPTY_MNTNS: a mount namespace holding a clone of the parent's
     * namespace root and nothing else.  The empty namespace belongs to the
     * child alone, so -- unlike the unshare(2) spelling -- the probe does not
     * disturb the parent, and the child reports its observations through its
     * exit status. */
    static const char *const rootfs_probes[] = {
        "/opt/thekernel-tests/portable/task-control-differential",
        "/bin/busybox",
        "/etc/passwd",
    };
    const char *rootfs_probe = NULL;
    int observed = 0;

    for (size_t index = 0; index < sizeof(rootfs_probes) / sizeof(rootfs_probes[0]); ++index) {
        if (access(rootfs_probes[index], F_OK) == 0) {
            rootfs_probe = rootfs_probes[index];
            break;
        }
    }
    /* The implication is applied before validation: `copy_process()` refuses
     * CLONE_NEWNS|CLONE_FS (kernel/fork.c:2011-2012), and by then
     * CLONE_EMPTY_MNTNS has already become CLONE_NEWNS
     * (kernel/fork.c:2703-2711). */
    args.flags = CLONE_EMPTY_MNTNS | CLONE_FS;
    args.exit_signal = 0;
    check(clone3_call(&args, sizeof(args)) == -1 && errno == EINVAL,
          "empty-mntns-implies-a-new-namespace");

    /* Both targets have to be reachable in the parent's namespace, or "gone in
     * the child" would say nothing; the child is a copy of this process and
     * reads the answers from here. */
    int rootfs_was_reachable = rootfs_probe != NULL && access(rootfs_probe, F_OK) == 0;
    int proc_was_reachable = access("/proc/uptime", F_OK) == 0;

    args.flags = CLONE_EMPTY_MNTNS;
    args.exit_signal = 17;
    fflush(stdout);
    child = clone3_call(&args, sizeof(args));
    if (child == 0) {
        _exit(empty_namespace_observations(rootfs_probe, rootfs_was_reachable,
                                           proc_was_reachable));
    }
    if (child < 0) {
        /* A guest without CAP_SYS_ADMIN cannot create a mount namespace. Both
         * kernels must then refuse the request as EPERM, not as EINVAL: the
         * flag itself is admitted either way. */
        check(errno == EPERM, "empty-mntns-without-capability");
    } else {
        check(waitpid((pid_t)child, &status, 0) == (pid_t)child && WIFEXITED(status),
              "empty-mntns-child-exits");
        if (WIFEXITED(status)) {
            observed = WEXITSTATUS(status);
        }
    }
    if (child > 0) {
        errno = observed;
        check((observed & (2 | 4 | 8)) == (2 | 4 | 8),
              "empty-mntns-child-root-is-namespace-root");
        errno = observed;
        check((observed & (16 | 32)) == (16 | 32), "empty-mntns-child-drops-submounts");
    }
    mark("EMPTY_MNTNS");
    done();
}

/* Each child retains its namespace descriptor before losing capability.
 * A shared fs_struct is forbidden only in the mount-only setns form; Linux
 * prepares a private temporary fs_struct for a mixed pidfd namespace set. */
static int mount_setns_child(int nsfd, unsigned mode, unsigned drop_cap) {
    struct cap_header_wire header = { CAP_VERSION_3, 0 };
    struct cap_data_wire caps[2];
    if (syscall(SYS_capget, &header, caps) != 0) return 10;
    int admin = (caps[0].effective & (1U << 21)) != 0;
    int chroot = (caps[0].effective & (1U << 18)) != 0;
    if (drop_cap != 0) {
        caps[0].effective &= ~(1U << drop_cap);
        if (syscall(SYS_capset, &header, caps) != 0) return 11;
    }
    int fd = nsfd;
    unsigned flags = 0x00020000U;
    if (mode == 2 || mode == 3) {
        fd = (int)syscall(434, getpid(), 0); /* pidfd_open */
        if (fd < 0) return 12;
        if (mode == 3) flags |= 0x04000000U; /* CLONE_NEWUTS */
    }
    errno = 0;
    long result = syscall(308, fd, flags); /* setns */
    int expected = (!admin || !chroot || drop_cap != 0) ? EPERM :
                   ((mode == 1 || mode == 2) ? EINVAL : 0);
    if (expected == 0 ? result != 0 : !(result == -1 && errno == expected)) {
        fprintf(stderr, "SETNS_MOUNT mode=%u drop=%u result=%ld errno=%d expected=%d\n",
                mode, drop_cap, result, errno, expected);
        return 13;
    }
    if (mode == 2 || mode == 3) close(fd);
    return 0;
}

static void nonmount_setns_cases(void) {
    int ready[2], hold[2];
    check(pipe(ready) == 0 && pipe(hold) == 0, "setns-owned-target-pipes");
    struct clone_args_wire args;
    memset(&args, 0, sizeof(args));
    args.flags = 0x10000000UL | 0x04000000UL; /* NEWUSER | NEWUTS */
    args.exit_signal = SIGCHLD;
    fflush(stdout);
    long target = clone3_call(&args, sizeof(args));
    if (target == 0) {
        close(ready[0]); close(hold[1]);
        if (syscall(170, "tk-setns-owner", 14) != 0) _exit(50);
        char byte = 'R';
        if (write(ready[1], &byte, 1) != 1) _exit(51);
        (void)read(hold[0], &byte, 1);
        _exit(0);
    }
    close(ready[1]); close(hold[0]);
    check(target > 0, "setns-descendant-user-owner");
    if (target > 0) {
        char byte = 0, path[128];
        check(read(ready[0], &byte, 1) == 1 && byte == 'R', "setns-target-ready");
        snprintf(path, sizeof(path), "/proc/%ld/ns/uts", target);
        int nsfd = open(path, O_RDONLY | O_CLOEXEC);
        int pidfd = (int)syscall(434, target, 0);
        check(nsfd >= 0 && pidfd >= 0, "setns-owner-descriptors");
        for (unsigned form = 0; form < 2; ++form) {
            for (unsigned drop = 0; drop < 2; ++drop) {
                fflush(stdout);
                pid_t probe = fork();
                check(probe >= 0, "setns-admin-probe-fork");
                if (probe == 0) {
                    struct cap_header_wire header = { CAP_VERSION_3, 0 };
                    struct cap_data_wire caps[2];
                    struct utsname before, after;
                    if (uname(&before) != 0 || syscall(SYS_capget, &header, caps) != 0) _exit(52);
                    if (drop) caps[0].effective &= ~(1U << 21);
                    int own_admin = (caps[0].effective & (1U << 21)) != 0;
                    if (syscall(SYS_capset, &header, caps) != 0) _exit(53);
                    errno = 0;
                    long joined = syscall(308, form ? pidfd : nsfd, 0x04000000U);
                    if (own_admin ? joined != 0 : !(joined == -1 && errno == EPERM)) _exit(54);
                    if (uname(&after) != 0 ||
                        strcmp(after.nodename, own_admin ? "tk-setns-owner" : before.nodename) != 0) _exit(55);
                    _exit(0);
                }
                if (probe > 0) {
                    int status = 0;
                    check(waitpid(probe, &status, 0) == probe && WIFEXITED(status) && WEXITSTATUS(status) == 0,
                          "setns-target-owner-does-not-replace-own-admin");
                    if (WIFEXITED(status) && WEXITSTATUS(status))
                        fprintf(stderr, "SETNS_ADMIN_CHILD status=%d form=%u drop=%u\n", WEXITSTATUS(status), form, drop);
                }
            }
        }
        if (nsfd >= 0) close(nsfd);
        if (pidfd >= 0) close(pidfd);
        close(hold[1]); hold[1] = -1;
        int status = 0;
        check(waitpid((pid_t)target, &status, 0) == target && WIFEXITED(status) && WEXITSTATUS(status) == 0,
              "setns-target-teardown");
    }
    close(ready[0]); if (hold[1] >= 0) close(hold[1]);
    mark("TARGET_AND_INSTALLED_ADMIN_DOMAINS");

    int parent_pidns = open("/proc/self/ns/pid", O_RDONLY | O_CLOEXEC);
    check(parent_pidns >= 0, "parent-pidns-descriptor");
    memset(&args, 0, sizeof(args));
    args.flags = 0x20000000UL; /* NEWPID */
    args.exit_signal = SIGCHLD;
    fflush(stdout);
    long child = clone3_call(&args, sizeof(args));
    if (child == 0) {
        errno = 0;
        _exit(syscall(308, parent_pidns, 0x20000000U) == -1 && errno == EINVAL ? 0 : 56);
    }
    if (child < 0) check(errno == EPERM, "pidns-capability");
    else {
        int status = 0;
        check(waitpid((pid_t)child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) == 0,
              "pidns-parent-entry-einval");
    }
    if (parent_pidns >= 0) close(parent_pidns);
    mark("PID_ANCESTRY_EINVAL");
}

static void chroot_namespace_case(void) {
    begin("userns-root.raw-differential");
    char directory[] = "/var/tmp/thekernel-userns-chroot.XXXXXX";
    check(mkdtemp(directory) != NULL, "chroot-fixture-directory");
    for (unsigned api = 0; api < 2; ++api) {
        fflush(stdout);
        pid_t probe = fork();
        check(probe >= 0, "chroot-probe-fork");
        if (probe == 0) {
            if (chroot(directory) != 0 || chdir("/") != 0) _exit(60);
            errno = 0;
            long result;
            if (api == 0) result = syscall(272, 0x10000000UL); /* unshare NEWUSER */
            else {
                struct clone_args_wire args;
                memset(&args, 0, sizeof(args));
                args.flags = 0x10000000UL;
                args.exit_signal = SIGCHLD;
                result = clone3_call(&args, sizeof(args));
                if (result == 0) _exit(61);
                if (result > 0) { int status = 0; (void)waitpid((pid_t)result, &status, 0); _exit(62); }
            }
            _exit(result == -1 && errno == EPERM ? 0 : 63);
        }
        if (probe > 0) {
            int status = 0;
            check(waitpid(probe, &status, 0) == probe && WIFEXITED(status) && WEXITSTATUS(status) == 0,
                  "restricted-root-cannot-create-user-namespace");
        }
    }
    check(rmdir(directory) == 0, "chroot-fixture-teardown");
    mark("CLONE_AND_UNSHARE_CHROOT_EPERM");
    done();
}

static void pid_children_descriptor_case(void) {
    fflush(stdout);
    pid_t probe = fork();
    check(probe >= 0, "pid-children-probe-fork");
    if (probe == 0) {
        int active = open("/proc/self/ns/pid", O_RDONLY | O_CLOEXEC);
        int children = open("/proc/self/ns/pid_for_children", O_RDONLY | O_CLOEXEC);
        struct stat a, b, after;
        if (active < 0 || children < 0 || fstat(active, &a) || fstat(children, &b) || a.st_ino != b.st_ino) _exit(80);
        close(children);
        if (syscall(272, 0x20000000UL) != 0) _exit(81);
        children = open("/proc/self/ns/pid_for_children", O_RDONLY | O_CLOEXEC);
        int still_active = open("/proc/self/ns/pid", O_RDONLY | O_CLOEXEC);
        char label[128];
        ssize_t len = readlink("/proc/self/ns/pid_for_children", label, sizeof(label));
        if (children < 0 || still_active < 0 || fstat(children, &b) || fstat(still_active, &after)) _exit(82);
        if (a.st_ino != after.st_ino || a.st_ino == b.st_ino || len < 5 || memcmp(label, "pid:[", 5)) _exit(83);
        if (ioctl(children, 0xb703U) != 0x20000000) _exit(84);
        close(active); close(children); close(still_active);
        _exit(0);
    }
    if (probe > 0) {
        int status = 0;
        check(waitpid(probe, &status, 0) == probe && WIFEXITED(status) && WEXITSTATUS(status) == 0,
              "pid-children-retains-selected-not-active-namespace");
        if (WIFEXITED(status) && WEXITSTATUS(status)) fprintf(stderr, "PID_CHILDREN_DESCRIPTOR status=%d\n", WEXITSTATUS(status));
    }
    mark("PID_FOR_CHILDREN_REAL_IDENTITY");
}

static void mount_setns_case(void) {
    begin("setns.raw-differential");
    int fd = open("/proc/self/ns/mnt", O_RDONLY | O_CLOEXEC);
    check(fd >= 0, "open-mount-namespace");
    if (fd >= 0) {
        for (unsigned mode = 0; mode <= 3; ++mode) {
            for (unsigned drop = 0; drop <= 2; ++drop) {
                struct clone_args_wire args;
                memset(&args, 0, sizeof(args));
                args.flags = mode == 0 ? 0 : CLONE_FS;
                args.exit_signal = SIGCHLD;
                fflush(stdout);
                long child = clone3_call(&args, sizeof(args));
                if (child == 0) _exit(mount_setns_child(fd, mode, drop == 1 ? 18 : drop == 2 ? 21 : 0));
                check(child > 0, "clone-fs-admission-child");
                if (child > 0) {
                    int status = 0;
                    check(waitpid((pid_t)child, &status, 0) == child &&
                          WIFEXITED(status) && WEXITSTATUS(status) == 0,
                          "capabilities-and-fs-sharing");
                }
            }
        }
        close(fd);
    }
    nonmount_setns_cases();
    pid_children_descriptor_case();
    mark("MOUNT_CAPS_BEFORE_SHARED_FS");
    mark("MOUNT_ONLY_SHARED_FS_EINVAL");
    mark("PIDFD_MIXED_SET_PRIVATE_FS");
    done();
}

static int setpgid_stage(int fd) {
    if (fd < 0) return 1;
    ssize_t wrote = write(fd, "x", 1);
    if (wrote != 1) return 1;
    if (close(fd) != 0) return 1;
    /* Exec has now committed, so any later setpgid(2) from the parent has to
     * report EACCES; stay alive until the parent decides to kill us. */
    for (;;) {
        (void)pause();
    }
}

int main(int argc, char **argv) {
    if (argc == 3 && strcmp(argv[1], "--setpgid-stage") == 0) {
        char *end = NULL;
        long fd = strtol(argv[2], &end, 10);
        if (end == NULL || *end != '\0' || fd < 0 || fd > INT32_MAX) return 1;
        return setpgid_stage((int)fd);
    }

    prctl_name_case();
    prctl_timing_case();
    prctl_auxv_case();
    prctl_timer_restore_ids_case();
    prctl_cfi_case();
    arch_prctl_case();
    iopl_case();
    ioperm_case();
    capset_case();
    move_pages_case();
    modify_ldt_case();
    setpgid_case();
    clone3_case();
    mount_setns_case();
    chroot_namespace_case();

    if (failures != 0) {
        fprintf(stderr, "THEKERNEL_TASK_CONTROL_FAILURES %d\n", failures);
        return 1;
    }
    puts("THEKERNEL_TASK_CONTROL_OK");
    return 0;
}
