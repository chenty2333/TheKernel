#define _GNU_SOURCE
#include <errno.h>
#include <linux/capability.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/resource.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <unistd.h>

/* Linux v7.2.3: kernel/kcmp.c:135-225; kernel/sched/syscalls.c:1360-1363;
 * arch/x86/kernel/uprobes.c:373-438,804-813; fs/open.c:588-615,1530-1536;
 * kernel/acct.c:293-309. Privileged operations are exercised only after
 * dropping every capability in a child: no terminal or accounting mutation.
 */
#define BAD ((void *)(uintptr_t)1)
static const char *active;
static void check(int good, const char *stage) {
    if (!good) {
        fprintf(stderr, "THEKERNEL_TASK_ADMISSION_FAIL %s %s errno=%d\n", active, stage, errno);
        exit(1);
    }
}
#define ERROR(call, expected, stage) do { errno = 0; long r_ = (call); \
    check(r_ == -1 && errno == (expected), (stage)); } while (0)
static void begin(const char *name) { active = name; printf("THEKERNEL_ABI_CASE %s.raw-differential\n", name); }
static void mark(const char *name) { printf("THEKERNEL_ABI_ASSERT %s.raw-differential %s pass\n", active, name); }
static void done(void) { printf("THEKERNEL_ABI_RESULT %s.raw-differential pass\n", active); }

static void denied_operation(int kind) {
    pid_t child = fork(); check(child >= 0, "denial-fork");
    if (!child) {
        struct __user_cap_header_struct header = {_LINUX_CAPABILITY_VERSION_3, 0};
        struct __user_cap_data_struct caps[2] = {{0}, {0}};
        if (syscall(SYS_capset, &header, caps) || syscall(SYS_capget, &header, caps) ||
            caps[0].effective || caps[1].effective || caps[0].permitted || caps[1].permitted)
            _exit(2);
        if (kind == 0) {
            ERROR(syscall(SYS_acct, BAD), EPERM, "capability-before-path");
            ERROR(syscall(SYS_acct, NULL), EPERM, "disable-also-requires-capability");
        } else if (kind == 1) {
            ERROR(syscall(SYS_vhangup), EPERM, "capability-before-terminal");
        } else {
            ERROR(syscall(SYS_chroot, BAD), EFAULT, "path-before-capability");
            ERROR(syscall(SYS_chroot, "/"), EPERM, "resolved-path-needs-capability");
        }
        _exit(0);
    }
    int status;
    check(waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) == 0,
          "denied-child-status");
}

int main(void) {
    begin("sched_yield");
    pid_t tid = syscall(SYS_gettid);
    for (int i = 0; i < 16; ++i) check(syscall(SYS_sched_yield) == 0, "yield-return");
    check(syscall(SYS_gettid) == tid, "yield-retains-task");
    mark("ZERO_RETURN_SAME_TASK"); done();

    begin("kcmp");
    pid_t self = getpid();
    ERROR(syscall(SYS_kcmp, -1, self, -1, 0, 0), ESRCH, "lookup-before-type");
    ERROR(syscall(SYS_kcmp, self, self, -1, 0, 0), EINVAL, "unsupported-type");
    ERROR(syscall(SYS_kcmp, self, self, 0, -1UL, -1UL), EBADF, "missing-file");
    mark("LOOKUP_TYPE_FD_ORDER");
    int pipes[2]; check(pipe(pipes) == 0, "kcmp-pipe");
    int alias = dup(pipes[0]); check(alias >= 0, "kcmp-alias");
    check(syscall(SYS_kcmp, self, self, 0, pipes[0], alias) == 0, "same-description");
    long left = syscall(SYS_kcmp, self, self, 0, pipes[0], pipes[1]);
    long right = syscall(SYS_kcmp, self, self, 0, pipes[1], pipes[0]);
    check((left == 1 || left == 2) && right == 3 - left, "distinct-descriptions-order");
    check(syscall(SYS_kcmp, self, self, 1, 0, 0) == 0 &&
          syscall(SYS_kcmp, self, self, 2, 0, 0) == 0, "self-mm-and-files");
    check(close(alias) == 0 && close(pipes[0]) == 0 && close(pipes[1]) == 0, "kcmp-close");
    mark("OFD_IDENTITY_AND_SELF_RESOURCES"); done();

    begin("uprobe");
    ERROR(syscall(336), ENXIO, "not-a-trampoline");
    mark("EXTERNAL_CALL_ENXIO"); done();
    begin("uretprobe");
    pid_t child = fork(); check(child >= 0, "uretprobe-fork");
    if (!child) {
        struct rlimit limit = {0}; (void)setrlimit(RLIMIT_CORE, &limit);
        signal(SIGILL, SIG_DFL);
        sigset_t set; sigemptyset(&set); sigaddset(&set, SIGILL);
        if (sigprocmask(SIG_UNBLOCK, &set, NULL)) _exit(2);
        syscall(335); _exit(3);
    }
    int status;
    check(waitpid(child, &status, 0) == child && WIFSIGNALED(status) && WTERMSIG(status) == SIGILL,
          "external-call-forces-sigill");
    mark("EXTERNAL_CALL_SIGILL"); done();

    begin("acct"); denied_operation(0); mark("CAPABILITY_BEFORE_PATH"); done();
    begin("vhangup"); denied_operation(1); mark("CAPABILITY_BEFORE_TERMINAL"); done();
    begin("chroot"); denied_operation(2); mark("PATH_BEFORE_CAPABILITY"); done();
    puts("THEKERNEL_TASK_ADMISSION_DIFFERENTIAL_OK");
    return 0;
}
