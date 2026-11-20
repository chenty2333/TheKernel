#define _GNU_SOURCE

/* Run only against the explicitly enabled profile. ENOSYS, a missing grant,
 * and an always-zero yield are all failures, never a supported skip. */
#include <errno.h>
#include <pthread.h>
#include <sched.h>
#include <signal.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/syscall.h>
#include <unistd.h>

#define SLICE_PRCTL 79
#define SLICE_GET 1UL
#define SLICE_SET 2UL
#define SLICE_ON 1UL
#define SLICE_YIELD 471L
#define ENOTSUPP_KERNEL 524
#define RSEQ_UNREGISTER 1UL
#define RSEQ_SLICE_DEFAULT_ON 2UL
#define SLICE_AVAILABLE (1U << 4)
#define SLICE_ENABLED (1U << 5)
#define SIG_RSEQ 0x53053053U
#define SLICE_CASE "rseq_slice_yield.enabled-differential"

struct rseq_abi {
    uint32_t cpu_start, cpu;
    uint64_t rseq_cs;
    uint32_t flags, node, mm_cid;
    union {
        uint32_t word;
        struct { uint8_t request, granted; uint16_t reserved; } fields;
    } control;
    uint8_t extra;
};

static volatile struct rseq_abi area __attribute__((aligned(64)));
static _Atomic int stop_peer;
static _Atomic unsigned long peer_progress;

static void check(int passed, const char *name)
{
    if (!passed) {
        fprintf(stderr, "THEKERNEL_RSEQ_SLICE_FAIL %s errno=%d\n", name, errno);
        _exit(1);
    }
}

static void mark(const char *name)
{
    printf("THEKERNEL_ABI_ASSERT " SLICE_CASE " %s pass\n", name);
}

static void timeout(int signo)
{
    (void)signo;
    static const char message[] = "THEKERNEL_RSEQ_SLICE_FAIL missing-irq-grant-or-hard-revoke\n";
    (void)write(STDERR_FILENO, message, sizeof(message) - 1);
    _exit(1);
}

static void pause_cpu(void) { __asm__ __volatile__("pause" ::: "memory"); }

static long native_syscall0(long number)
{
    long result;
    __asm__ __volatile__("syscall" : "=a"(result) : "a"(number) : "rcx", "r11", "memory");
    return result;
}

static long policy(unsigned long command, unsigned long flags)
{
    return syscall(SYS_prctl, SLICE_PRCTL, command, flags, 0UL, 0UL);
}

static long reg(unsigned size, unsigned long flags)
{
    return syscall(SYS_rseq, &area, size, flags, SIG_RSEQ);
}

static void *peer(void *opaque)
{
    (void)opaque;
    check(policy(SLICE_GET, 0) == 0, "clone-vm-clears-slice-opt-in");
    while (!atomic_load_explicit(&stop_peer, memory_order_relaxed)) {
        atomic_fetch_add_explicit(&peer_progress, 1, memory_order_relaxed);
        pause_cpu();
    }
    return NULL;
}

static void await_grant(void)
{
    do {
        area.control.fields.request = 1;
        while (area.control.fields.request)
            pause_cpu();
    } while (!area.control.fields.granted);
}

int main(int argc, char **argv)
{
    if (!getenv("TK_RSEQ_SLICE_REEXEC")) {
        check(setenv("GLIBC_TUNABLES", "glibc.pthread.rseq=0", 1) == 0 &&
              setenv("TK_RSEQ_SLICE_REEXEC", "1", 1) == 0, "prepare-reexec");
        if (argc && argv[0] && argv[0][0] == '/')
            execl(argv[0], argv[0], (char *)NULL);
        execl("/proc/self/exe", "rseq-slice-differential", (char *)NULL);
        check(0, "disable-libc-rseq");
    }

    setvbuf(stdout, NULL, _IOLBF, 0);
    puts("THEKERNEL_ABI_CASE " SLICE_CASE);

    check(native_syscall0(SLICE_YIELD) == 0, "yield-without-grant");
    check(policy(SLICE_GET, 0) == 0, "opt-in-initially-off");
    check(policy(SLICE_SET, SLICE_ON) == -1 && errno == ENXIO, "no-registration-enxio");
    check(policy(SLICE_GET, 1) == -1 && errno == EINVAL, "get-rejects-arg3");
    check(policy(SLICE_SET, 2) == -1 && errno == EINVAL, "set-rejects-reserved-bits");
    area.control.word = 0xa5a5a5a5U;
    check(reg(32, RSEQ_SLICE_DEFAULT_ON) == 0, "legacy-register");
    check(area.flags == 0 && area.control.word == 0xa5a5a5a5U, "legacy-control-untouched");
    check(policy(SLICE_SET, SLICE_ON) == -1 && errno == ENOTSUPP_KERNEL, "legacy-cannot-opt-in");
    check(reg(32, RSEQ_UNREGISTER) == 0, "legacy-unregister");
    check(reg(33, RSEQ_SLICE_DEFAULT_ON) == 0, "modern-register");
    check(area.flags == (SLICE_AVAILABLE | SLICE_ENABLED) && area.control.word == 0 &&
          policy(SLICE_GET, 0) == 1, "default-on-visible");
    check(policy(SLICE_SET, 0) == 0 && area.flags == SLICE_AVAILABLE &&
          policy(SLICE_GET, 0) == 0, "disable-visible");
    check(policy(SLICE_SET, SLICE_ON) == 0 &&
          area.flags == (SLICE_AVAILABLE | SLICE_ENABLED), "enable-visible");
    mark("V2_REGISTRATION_AND_PRCTL");

    cpu_set_t affinity;
    check(sched_getaffinity(0, sizeof(affinity), &affinity) == 0, "get-affinity");
    /* Prefer a non-housekeeping CPU like the upstream slice test. */
    int cpu = 1;
    while (cpu < CPU_SETSIZE && !CPU_ISSET(cpu, &affinity))
        cpu++;
    if (cpu == CPU_SETSIZE && CPU_ISSET(0, &affinity))
        cpu = 0;
    check(cpu < CPU_SETSIZE, "available-cpu");
    CPU_ZERO(&affinity);
    CPU_SET(cpu, &affinity);
    check(sched_setaffinity(0, sizeof(affinity), &affinity) == 0, "pin-contention");
    check(signal(SIGALRM, timeout) != SIG_ERR, "arm-test-failure-handler");
    alarm(8);
    pthread_t worker;
    check(!pthread_create(&worker, NULL, peer, NULL), "start-peer");
    while (!atomic_load_explicit(&peer_progress, memory_order_relaxed))
        pause_cpu();

    long yielded;
    do {
        await_grant();
        yielded = native_syscall0(SLICE_YIELD);
        check(yielded == 0 || yielded == 1, "native-yield-verdict");
        check(area.control.word == 0, "yield-clears-control");
    } while (yielded == 0); /* The extension may expire before kernel entry. */
    check(native_syscall0(SLICE_YIELD) == 0, "true-result-consumed");
    mark("IRQ_GRANT_YIELDS");

    await_grant();
    const unsigned long progress = atomic_load_explicit(&peer_progress, memory_order_relaxed);
    /* No other syscall assists the expiry; the runnable peer must get CPU. */
    while (area.control.fields.granted ||
           atomic_load_explicit(&peer_progress, memory_order_relaxed) == progress)
        pause_cpu();
    check(area.control.word == 0 && native_syscall0(SLICE_YIELD) == 0, "expired-not-yielded");
    mark("IRQ_GRANT_EXPIRES_WITHOUT_SYSCALL");

    const long pid = native_syscall0(SYS_getpid);
    await_grant();
    check(native_syscall0(SYS_getpid) == pid && area.control.word == 0,
          "unrelated-syscall-relinquishes-grant");
    check(native_syscall0(SLICE_YIELD) == 0, "ordinary-syscall-not-yielded");
    mark("UNRELATED_SYSCALL_REVOKES");
    atomic_store_explicit(&stop_peer, 1, memory_order_relaxed);
    check(!pthread_join(worker, NULL), "retire-peer");
    alarm(0);
    check(reg(33, RSEQ_UNREGISTER) == 0 && policy(SLICE_GET, 0) == 0,
          "unregister-clears-opt-in");
    mark("UNREGISTER_CLEARS_OPT_IN");
    puts("THEKERNEL_ABI_RESULT " SLICE_CASE " pass");
    puts("THEKERNEL_RSEQ_SLICE_DIFFERENTIAL_OK");
    return 0;
}
