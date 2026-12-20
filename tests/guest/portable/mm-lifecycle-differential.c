#define _GNU_SOURCE
#include <cpuid.h>
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/resource.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <unistd.h>

/* Linux v7.2.3 mm/mremap.c:1825-1875,2023-2075;
 * mm/mmap.c:1086-1195; mm/mlock.c:780-788;
 * mm/secretmem.c:121-133,164-181,224-237;
 * mm/mprotect.c:818-876,993-1041; arch/x86/include/asm/pkeys.h:53-114;
 * arch/x86/include/asm/mmu_context.h:156-163; arch/x86/kernel/fpu/xstate.c:1083-1093.
 * No huge pages, pinning, allocation-failure injection or timing assertions.
 */
#ifndef SYS_memfd_secret
#define SYS_memfd_secret 447
#endif
#define PAGE 4096UL
static const char *active;
static void check(int good, const char *stage) {
    if (!good) {
        fprintf(stderr, "THEKERNEL_MM_LIFECYCLE_FAIL %s %s errno=%d\n", active, stage, errno);
        exit(1);
    }
}
#define ERROR(call, expected, stage) do { errno = 0; long r_ = (long)(call); \
    check(r_ == -1 && errno == (expected), (stage)); } while (0)
static void begin(const char *name) { active = name; printf("THEKERNEL_ABI_CASE %s.raw-differential\n", name); }
static void mark(const char *name) { printf("THEKERNEL_ABI_ASSERT %s.raw-differential %s pass\n", active, name); }
static void done(void) { printf("THEKERNEL_ABI_RESULT %s.raw-differential pass\n", active); }

static void remap_case(void) {
    begin("mremap");
    char *source = mmap(NULL, 2 * PAGE, PROT_READ | PROT_WRITE,
                        MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    check(source != MAP_FAILED, "source-map");
    memset(source, 0x35, PAGE); memset(source + PAGE, 0x67, PAGE);
    ERROR(syscall(SYS_mremap, source + 1, PAGE, PAGE, 0, 0), EINVAL, "unaligned-source");
    ERROR(syscall(SYS_mremap, source, PAGE, 0, 0, 0), EINVAL, "zero-new-length");
    ERROR(syscall(SYS_mremap, source, PAGE, PAGE, 8, 0), EINVAL, "unknown-flags");
    ERROR(syscall(SYS_mremap, source, PAGE, PAGE, MREMAP_FIXED, 0), EINVAL, "fixed-needs-maymove");
    check(source[0] == 0x35 && source[PAGE] == 0x67, "rejection-preserves-bytes");
    mark("GEOMETRY_FLAGS_PRESERVE_SOURCE");
    check((void *)syscall(SYS_mremap, source, 2 * PAGE, PAGE, 0, 0) == source,
          "shrink-in-place");
    unsigned char resident;
    ERROR(syscall(SYS_mincore, source + PAGE, PAGE, &resident), ENOMEM, "shrink-unmaps-tail");
    check(source[PAGE - 1] == 0x35, "shrink-keeps-prefix");
    mark("SHRINK_PREFIX_AND_UNMAP");
    char *destination = mmap(NULL, 3 * PAGE, PROT_NONE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    check(destination != MAP_FAILED, "destination-reservation");
    check((void *)syscall(SYS_mremap, source, PAGE, 2 * PAGE,
                         MREMAP_MAYMOVE | MREMAP_FIXED, destination) == destination,
          "fixed-grow-move");
    ERROR(syscall(SYS_mincore, source, PAGE, &resident), ENOMEM, "move-removes-source");
    check(destination[0] == 0x35 && destination[PAGE - 1] == 0x35,
          "move-preserves-prefix");
    for (size_t i = PAGE; i < 2 * PAGE; ++i) check(destination[i] == 0, "growth-zeroes");
    destination[PAGE] = 0x48;
    check(munmap(destination, 3 * PAGE) == 0, "move-cleanup");
    mark("FIXED_MOVE_GROWTH_AND_TEARDOWN"); done();
}

static void remap_file_case(void) {
    begin("remap_file_pages");
    int fd = syscall(SYS_memfd_create, "remap-pages", 1);
    check(fd >= 0 && ftruncate(fd, 2 * PAGE) == 0, "file-fixture");
    char *map = mmap(NULL, 2 * PAGE, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    check(map != MAP_FAILED, "shared-map");
    map[0] = 'a'; map[PAGE] = 'b';
    ERROR(syscall(SYS_remap_file_pages, map, PAGE, PROT_READ, 0, 0), EINVAL, "nonzero-prot");
    ERROR(syscall(SYS_remap_file_pages, map, PAGE - 1, 0, 0, 0), EINVAL, "size-rounded-zero");
    ERROR(syscall(SYS_remap_file_pages, map, 2 * PAGE, 0, -1UL, 0), EINVAL, "offset-overflow");
    char *private = mmap(NULL, PAGE, PROT_READ | PROT_WRITE, MAP_PRIVATE, fd, 0);
    check(private != MAP_FAILED, "private-map");
    ERROR(syscall(SYS_remap_file_pages, private, PAGE, 0, 0, 0), EINVAL, "private-vma-rejected");
    check(map[0] == 'a' && map[PAGE] == 'b', "rejections-keep-file");
    mark("PROT_RANGE_SHARED_ADMISSION");
    check(syscall(SYS_remap_file_pages, map + 1, PAGE + 1, 0, 1, 0) == 0,
          "page-rounded-retarget");
    check(map[0] == 'b' && map[PAGE] == 'b', "offset-retarget");
    *(volatile char *)map = 'c'; char byte;
    check(*(volatile char *)(map + PAGE) == 'c' && pread(fd, &byte, 1, PAGE) == 1 && byte == 'c',
          "shared-alias-content");
    check(munmap(map, 2 * PAGE) == 0 && munmap(private, PAGE) == 0 && close(fd) == 0,
          "remap-file-cleanup");
    mark("PAGE_ROUNDING_SHARED_OFFSET"); done();
}

static unsigned long locked_kib(void) {
    FILE *file = fopen("/proc/self/status", "r"); check(file != NULL, "status-open");
    char line[256]; unsigned long result = ~0UL;
    while (fgets(line, sizeof(line), file))
        if (sscanf(line, "VmLck: %lu kB", &result) == 1) break;
    check(fclose(file) == 0 && result != ~0UL, "status-locked-field");
    return result;
}

static void unlock_case(void) {
    begin("munlockall");
    check(syscall(SYS_munlockall) == 0 && locked_kib() == 0, "initial-unlock");
    char *map = mmap(NULL, PAGE, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    check(map != MAP_FAILED, "lock-map"); map[0] = 'x';
    check(mlock(map, PAGE) == 0 && locked_kib() >= PAGE / 1024, "lock-accounted");
    check(syscall(SYS_munlockall) == 0 && locked_kib() == 0 && map[0] == 'x',
          "unlock-clears-accounting-not-mapping");
    check(syscall(SYS_munlockall) == 0 && munmap(map, PAGE) == 0, "unlock-idempotent-cleanup");
    mark("LOCK_ACCOUNTING_AND_MAPPING_PRESERVED"); done();
}

static void secret_case(void) {
    begin("memfd_secret");
    ERROR(syscall(SYS_memfd_secret, 1), EINVAL, "not-mfd-cloexec");
    int fd = syscall(SYS_memfd_secret, O_CLOEXEC);
    check(fd >= 0 && fcntl(fd, F_GETFD) == FD_CLOEXEC &&
          fcntl(fd, F_GETFL) == (O_RDWR | 0100000), "secret-fd-flags");
    check(ftruncate(fd, 0) == 0 && ftruncate(fd, PAGE) == 0, "first-size");
    ERROR(ftruncate(fd, 0), EINVAL, "size-frozen");
    ERROR(syscall(SYS_read, fd, (void *)1, 1), EINVAL, "no-read-operation");
    ERROR(mmap(NULL, PAGE, PROT_READ | PROT_WRITE, MAP_PRIVATE, fd, 0), EINVAL,
          "private-map-rejected");
    mark("FLAGS_SIZE_AND_SHARED_ONLY");
    char *map = mmap(NULL, PAGE, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    check(map != MAP_FAILED, "secret-map");
    check(map[0] == 0 && map[PAGE - 1] == 0, "secret-initial-zero");
    map[0] = 's'; check(close(fd) == 0 && map[0] == 's', "mapping-retains-secret");
    check(munmap(map, PAGE) == 0, "secret-final-unmap");
    mark("ZEROED_MAPPING_RETAINS_FILE"); done();
}

static void pkey_cases(void) {
    unsigned eax, ebx, ecx, edx;
    int enabled = __get_cpuid_count(7, 0, &eax, &ebx, &ecx, &edx) && (ecx & (1U << 4));
    begin("pkey_alloc");
    ERROR(syscall(SYS_pkey_alloc, 1, 0), EINVAL, "flags-before-feature");
    ERROR(syscall(SYS_pkey_alloc, 0, 4), EINVAL, "rights-before-feature");
    errno = 0; int key = syscall(SYS_pkey_alloc, 0, 2);
    if (enabled) {
        check(key > 0 && key < 16, "allocated-key");
        unsigned pkru, hi;
        __asm__ volatile(".byte 0x0f,0x01,0xee" : "=a"(pkru), "=d"(hi) : "c"(0));
        check(((pkru >> (2 * key)) & 3) == 2, "initial-pkru-write-disable");
    } else {
        /* Key zero is consumed by failed PKRU initialization, not granted. */
        check(key == -1 && errno == EINVAL, "no-ospke-first-allocation");
        ERROR(syscall(SYS_pkey_alloc, 0, 2), ENOSPC, "no-ospke-second-allocation");
    }
    mark("FLAGS_RIGHTS_AND_FEATURE_STATE"); done();
    begin("pkey_mprotect");
    char *map = mmap(NULL, PAGE, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    check(map != MAP_FAILED, "pkey-map"); map[0] = 'k';
    ERROR(syscall(SYS_pkey_mprotect, map + 1, 0, PROT_READ, 16), EINVAL, "alignment-before-empty");
    check(syscall(SYS_pkey_mprotect, map, 0, PROT_READ, 16) == 0, "empty-before-key");
    ERROR(syscall(SYS_pkey_mprotect, map, PAGE, PROT_READ, 16), EINVAL, "unallocated-key");
    check(syscall(SYS_pkey_mprotect, map, PAGE, PROT_READ | PROT_WRITE, -1) == 0 && map[0] == 'k',
          "minus-one-ordinary-mprotect");
    mark("GEOMETRY_AND_MINUS_ONE_KEY");
    if (enabled) {
        check(syscall(SYS_pkey_mprotect, map, PAGE, PROT_READ | PROT_WRITE, key) == 0 && map[0] == 'k',
              "apply-allocated-key");
        pid_t child = fork(); check(child >= 0, "pkey-fault-fork");
        if (!child) {
            struct rlimit limit = {0}; (void)setrlimit(RLIMIT_CORE, &limit);
            *(volatile char *)map = 'z'; _exit(1);
        }
        int status;
        check(waitpid(child, &status, 0) == child && WIFSIGNALED(status) && WTERMSIG(status) == SIGSEGV,
              "write-disabled-key-fault");
        check(syscall(SYS_pkey_mprotect, map, PAGE, PROT_READ | PROT_WRITE, 0) == 0,
              "restore-default-key");
        map[0] = 'r';
    }
    check(munmap(map, PAGE) == 0, "pkey-unmap");
    mark("FEATURE_MATCHED_PROTECTION"); done();
    begin("pkey_free");
    ERROR(syscall(SYS_pkey_free, -1), EINVAL, "negative-key");
    ERROR(syscall(SYS_pkey_free, 16), EINVAL, "out-of-range-key");
    if (enabled) {
        check(syscall(SYS_pkey_free, key) == 0, "free-allocated-key");
        ERROR(syscall(SYS_pkey_free, key), EINVAL, "double-free");
        int again = syscall(SYS_pkey_alloc, 0, 0);
        check(again == key && syscall(SYS_pkey_free, again) == 0, "reuse-lowest-free-key");
    }
    mark("INVALID_AND_ALLOCATED_KEY_LIFETIME");
    /* Isolate default-key release and check the inherited state without OSPKE. */
    pid_t child = fork(); check(child >= 0, "default-key-fork");
    if (!child) {
        char *page = mmap(NULL, PAGE, PROT_READ | PROT_WRITE,
                          MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
        check(page != MAP_FAILED, "default-key-page"); page[0] = 'd';
        if (enabled) {
            check(syscall(SYS_pkey_free, 0) == 0, "release-default-key");
            ERROR(syscall(SYS_pkey_free, 0), EINVAL, "default-key-double-free");
        } else {
            ERROR(syscall(SYS_pkey_free, 0), EINVAL, "no-ospke-default-key");
        }
        ERROR(syscall(SYS_pkey_mprotect, page, PAGE, PROT_READ | PROT_WRITE, 0),
              EINVAL, "default-key-unavailable");
        check(syscall(SYS_pkey_mprotect, page, PAGE, PROT_READ | PROT_WRITE, -1) == 0 &&
              page[0] == 'd', "ordinary-mprotect-without-default-key");
        errno = 0; long reused = syscall(SYS_pkey_alloc, 0, 0);
        if (enabled) check(reused == 0, "reuse-default-key");
        else check(reused == -1 && errno == ENOSPC, "no-ospke-inherited-exhaustion");
        _exit(0);
    }
    int status;
    check(waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) == 0,
          "default-key-child-status");
    mark("DEFAULT_KEY_RELEASE_AND_REUSE"); done();
}

int main(void) {
    remap_case(); remap_file_case(); unlock_case(); secret_case(); pkey_cases();
    puts("THEKERNEL_MM_LIFECYCLE_DIFFERENTIAL_OK");
    return 0;
}
