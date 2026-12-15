#define _GNU_SOURCE
#include <cpuid.h>
#include <errno.h>
#include <limits.h>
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

/* Requires CONFIG_X86_USER_SHADOW_STACK and a committed CPU feature.
 * Linux v7.2.3 arch/x86/kernel/shstk.c:46-72,100-117,542-569.
 * Normal loads/stores only: the probe never enables CET for its own call stack.
 * Unavailable hardware is a distinct exit 77, never supported-path success. */
#ifndef SYS_map_shadow_stack
#define SYS_map_shadow_stack 453
#endif
static void check(int good, const char *stage) {
    if (!good) {
        fprintf(stderr, "THEKERNEL_SHADOW_STACK_FAIL %s errno=%d\n", stage, errno);
        exit(1);
    }
}
#define ERROR(call, expected, stage) do { errno = 0; long r_ = (call); \
    check(r_ == -1 && errno == (expected), (stage)); } while (0)
static int advertised(void) {
    FILE *file = fopen("/proc/cpuinfo", "r"); check(file != NULL, "cpuinfo-open");
    char line[8192]; int supported = 0;
    while (fgets(line, sizeof(line), file)) {
        if (strncmp(line, "flags", 5)) continue;
        char *word = strtok(line, " \t:\n");
        while (word) { if (!strcmp(word, "user_shstk")) supported = 1; word = strtok(NULL, " \t:\n"); }
        break;
    }
    check(fclose(file) == 0, "cpuinfo-close");
    return supported;
}
int main(int argc, char **argv) {
    int hosted = argc == 2 && !strcmp(argv[1], "--hosted");
    if (argc != 1 && !hosted) return 2;
    unsigned a, b, c, d;
    check(__get_cpuid_count(7, 0, &a, &b, &c, &d), "cpuid-leaf-7");
    int hardware = c & (1U << 7);
    int supported = advertised();
    if (!supported) {
        ERROR(syscall(SYS_map_shadow_stack, 0, 4096, 0), EOPNOTSUPP, "unavailable-feature");
        ERROR(syscall(SYS_map_shadow_stack, 1, 0, UINT_MAX), EOPNOTSUPP, "feature-before-arguments");
        if (hosted && !hardware) {
            puts("THEKERNEL_ABI_CASE map_shadow_stack.no-shstk");
            puts("THEKERNEL_ABI_ASSERT map_shadow_stack.no-shstk CPUID_ABSENT_EOPNOTSUPP pass");
            puts("THEKERNEL_ABI_RESULT map_shadow_stack.no-shstk pass");
            puts("THEKERNEL_SHADOW_STACK_REJECTION_OK");
            return 0;
        }
        printf("THEKERNEL_SHADOW_STACK_UNAVAILABLE cpuid_shstk=%d user_shstk=0 errno=%d\n",
               !!hardware, EOPNOTSUPP);
        return 77;
    }
    check(hardware, "advertised-feature-has-hardware");
    puts("THEKERNEL_ABI_CASE map_shadow_stack.raw-differential");
    ERROR(syscall(SYS_map_shadow_stack, 0, 0, 2), EINVAL, "flags-before-size");
    ERROR(syscall(SYS_map_shadow_stack, 1, 7, 1), ENOSPC, "small-token-before-address");
    ERROR(syscall(SYS_map_shadow_stack, 4096, ULONG_MAX, 0), ERANGE, "address-before-overflow");
    ERROR(syscall(SYS_map_shadow_stack, 4096, 9, 1), ERANGE, "address-before-token-alignment");
    ERROR(syscall(SYS_map_shadow_stack, 0, ULONG_MAX, 0), EOVERFLOW, "rounding-overflow");
    ERROR(syscall(SYS_map_shadow_stack, 0, ULONG_MAX, 1), EOVERFLOW, "rounding-before-token-alignment");
    ERROR(syscall(SYS_map_shadow_stack, 0, 9, 1), EINVAL, "unaligned-token");
    puts("THEKERNEL_ABI_ASSERT map_shadow_stack.raw-differential SUPPORTED_ARGUMENT_ORDER pass");
    /* The native flags parameter is unsigned int. High register bits are not flags. */
    long result = syscall(SYS_map_shadow_stack, 0, 16, (1UL << 32) | 1);
    check(result != -1 && (unsigned long)result >= (1UL << 32) && !(result & 4095), "supported-map");
    volatile uint64_t *map = (void *)(uintptr_t)result;
    check(map[0] == 0 && map[1] == (((uint64_t)result + 16) | 1) && map[2] == 0,
          "requested-offset-restore-token");
    pid_t child = fork(); check(child >= 0, "normal-write-fork");
    if (!child) {
        struct rlimit limit = {0}; (void)setrlimit(RLIMIT_CORE, &limit);
        map[0] = 1; _exit(1);
    }
    int status;
    check(waitpid(child, &status, 0) == child && WIFSIGNALED(status) && WTERMSIG(status) == SIGSEGV,
          "normal-write-fault");
    check(map[0] == 0 && munmap((void *)(uintptr_t)result, 4096) == 0, "mapping-teardown");
    puts("THEKERNEL_ABI_ASSERT map_shadow_stack.raw-differential SUPPORTED_TOKEN_WRITE_PROTECTION_TEARDOWN pass");
    puts("THEKERNEL_ABI_RESULT map_shadow_stack.raw-differential pass");
    puts("THEKERNEL_SHADOW_STACK_DIFFERENTIAL_OK");
    return 0;
}
