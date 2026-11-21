/* Evaluator-only pid 1 for a disposable, native Linux syscall oracle. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <grp.h>
#include <linux/audit.h>
#include <linux/filter.h>
#include <linux/seccomp.h>
#include <signal.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mount.h>
#include <sys/prctl.h>
#include <sys/reboot.h>
#include <sys/resource.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/sysmacros.h>
#include <sys/utsname.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#define PROBE_UID 65534
#define OUTPUT_BOUND (30 * 1024)
#define PROBE_WALL_MS 7000

#define ALLOW(name) \
    BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, SYS_##name, 0, 1), \
    BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_ALLOW)

static int restrict_probe(void) {
    /* The eight native targets, harmless local fixture setup, and the
     * static C runtime. No network, driver, tracing, fork/clone, namespace,
     * capability, scheduler mutation, or kernel administration interfaces. */
    struct sock_filter filter[] = {
        BPF_STMT(BPF_LD | BPF_W | BPF_ABS, offsetof(struct seccomp_data, arch)),
        BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, AUDIT_ARCH_X86_64, 1, 0),
        BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_KILL_PROCESS),
        BPF_STMT(BPF_LD | BPF_W | BPF_ABS, offsetof(struct seccomp_data, nr)),
        ALLOW(pipe2), ALLOW(readlinkat), ALLOW(eventfd2), ALLOW(dup3),
        ALLOW(rt_sigpending), ALLOW(getrusage), ALLOW(timerfd_create), ALLOW(getitimer),
        ALLOW(pipe), ALLOW(readlink), ALLOW(eventfd), ALLOW(dup), ALLOW(dup2),
        ALLOW(read), ALLOW(write), ALLOW(writev), ALLOW(close), ALLOW(lseek),
        ALLOW(open), ALLOW(openat), ALLOW(fstat), ALLOW(newfstatat), ALLOW(stat), ALLOW(lstat),
        ALLOW(mkdir), ALLOW(mkdirat), ALLOW(rmdir), ALLOW(unlink), ALLOW(unlinkat),
        ALLOW(symlink), ALLOW(symlinkat), ALLOW(fcntl), ALLOW(getcwd), ALLOW(chdir),
        ALLOW(poll), ALLOW(ppoll),
        ALLOW(brk), ALLOW(mmap), ALLOW(mprotect), ALLOW(munmap), ALLOW(madvise),
        ALLOW(arch_prctl), ALLOW(set_tid_address), ALLOW(set_robust_list), ALLOW(rseq),
        ALLOW(futex), ALLOW(getrandom), ALLOW(uname), ALLOW(getpid), ALLOW(gettid),
        ALLOW(getuid), ALLOW(getgid), ALLOW(geteuid), ALLOW(getegid),
        ALLOW(rt_sigaction), ALLOW(rt_sigprocmask), ALLOW(rt_sigreturn), ALLOW(rt_sigtimedwait),
        ALLOW(sigaltstack), ALLOW(kill), ALLOW(tgkill),
        ALLOW(timerfd_gettime), ALLOW(timerfd_settime), ALLOW(setitimer),
        ALLOW(clock_gettime), ALLOW(clock_nanosleep), ALLOW(nanosleep),
        ALLOW(getrlimit), ALLOW(setrlimit), ALLOW(prlimit64),
        ALLOW(execve), ALLOW(exit), ALLOW(exit_group),
        BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_KILL_PROCESS),
    };
    struct sock_fprog program = {
        .len = sizeof(filter) / sizeof(filter[0]),
        .filter = filter,
    };
    return prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) ||
           prctl(PR_SET_SECCOMP, SECCOMP_MODE_FILTER, &program);
}

static _Noreturn void finish(const char *state) {
    dprintf(STDERR_FILENO, "LINUX_FEEDBACK_%s\n", state);
    sync();
    if (reboot(RB_POWER_OFF)) perror("reboot");
    _exit(1);
}

static int limit(int resource, rlim_t soft, rlim_t hard) {
    const struct rlimit bounds = {soft, hard};
    return setrlimit(resource, &bounds);
}

static int store(const char *path, const char *text) {
    int fd = open(path, O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC, 0600);
    if (fd < 0) return -1;
    size_t length = strlen(text);
    ssize_t written = write(fd, text, length);
    int closed = close(fd);
    return written == (ssize_t)length && !closed ? 0 : -1;
}

static long long milliseconds(void) {
    struct timespec now;
    if (clock_gettime(CLOCK_MONOTONIC, &now)) finish("CLOCK_FAILED");
    return 1000LL * now.tv_sec + now.tv_nsec / 1000000;
}

static int console_fds(void) {
    int fd = open("/diskdev/console", O_RDWR);
    if (fd < 0) return -1;
    for (int i = 0; i <= STDERR_FILENO; i++)
        if (dup2(fd, i) < 0) return -1;
    if (fd > STDERR_FILENO) return close(fd);
    return 0;
}

static _Noreturn void child(int ready, int out, int err) {
    const int in = open("/dev/null", O_RDONLY | O_CLOEXEC);
    if (in >= 0 && dup2(in, STDIN_FILENO) >= 0 && dup2(out, STDOUT_FILENO) >= 0 &&
        dup2(err, STDERR_FILENO) >= 0 &&
        !chdir("/work") && !limit(RLIMIT_CPU, 2, 3) &&
        !limit(RLIMIT_FSIZE, OUTPUT_BOUND, OUTPUT_BOUND) &&
        !limit(RLIMIT_NOFILE, 64, 64) && !limit(RLIMIT_NPROC, 1, 1) &&
        !limit(RLIMIT_AS, 96 * 1024 * 1024, 96 * 1024 * 1024) &&
        !limit(RLIMIT_CORE, 0, 0) && !setgroups(0, NULL) &&
        !setresgid(PROBE_UID, PROBE_UID, PROBE_UID) &&
        !setresuid(PROBE_UID, PROBE_UID, PROBE_UID) && !restrict_probe()) {
        char *const argv[] = {"/probe", NULL};
        char *const env[] = {"LANG=C", "HOME=/work", "TMPDIR=/work", NULL};
        /* All explicit extra descriptors, including ready, are CLOEXEC.
         * /probe is the only executable readable by this uid in the image. */
        execve(argv[0], argv, env);
    }
    ssize_t reported = write(ready, "!", 1);
    (void)reported;
    _exit(125);
}

int main(void) {
    struct utsname version;
    if (getpid() != 1 || uname(&version) || strcmp(version.release, "7.2.3"))
        finish("WRONG_KERNEL");
    if (mount("devtmpfs", "/diskdev", "devtmpfs", MS_NOSUID | MS_NOEXEC, NULL) ||
        chmod("/diskdev", 0700) || console_fds() ||
        mount("/diskdev/vda", "/captures", "ext4", MS_NODEV | MS_NOSUID | MS_NOEXEC, NULL) ||
        chmod("/captures", 0700) ||
        mknod("/dev/null", S_IFCHR | 0666, makedev(1, 3)) || chmod("/dev/null", 0666) ||
        mount("tmpfs", "/work", "tmpfs", MS_NODEV | MS_NOSUID | MS_NOEXEC, "size=8m,mode=0700") ||
        chown("/work", PROBE_UID, PROBE_UID) ||
        mount("proc", "/proc", "proc", MS_NODEV | MS_NOSUID | MS_NOEXEC, "hidepid=2,subset=pid"))
        finish("SETUP_FAILED");

    int out = open("/captures/stdout", O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC, 0600);
    int err = open("/captures/stderr", O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC, 0600);
    int ready[2];
    if (out < 0 || err < 0 || pipe2(ready, O_CLOEXEC)) finish("CAPTURE_FAILED");
    pid_t pid = fork();
    if (!pid) {
        close(ready[0]);
        child(ready[1], out, err);
    }
    if (pid < 0) finish("FORK_FAILED");
    close(ready[1]);
    close(out);
    close(err);

    int status = 0, timed_out = 0;
    long long deadline = milliseconds() + PROBE_WALL_MS;
    for (;;) {
        pid_t got = waitpid(pid, &status, WNOHANG);
        if (got == pid) break;
        if (got < 0 && errno != EINTR) finish("WAIT_FAILED");
        if (milliseconds() >= deadline) {
            timed_out = 1;
            if (kill(pid, SIGKILL) && errno != ESRCH) finish("KILL_FAILED");
            do { got = waitpid(pid, &status, 0); } while (got < 0 && errno == EINTR);
            if (got != pid) finish("WAIT_FAILED");
            break;
        }
        usleep(20000);
    }

    int exited = WIFEXITED(status);
    int result = exited ? WEXITSTATUS(status) : 128 + WTERMSIG(status);
    const char *outcome = timed_out ? "timeout\n" : exited ? "exited\n" : "signal\n";
    char setup_error, result_text[16];
    ssize_t got = read(ready[0], &setup_error, 1);
    close(ready[0]);
    if (got < 0) finish("CAPTURE_FAILED");
    if (got == 1) outcome = "setup-failed\n";
    snprintf(result_text, sizeof(result_text), "%d\n", result);
    if (store("/captures/exit", result_text) ||
        store("/captures/outcome", outcome) ||
        store("/captures/complete", "LINUX_FEEDBACK_COMPLETE\n"))
        finish("CAPTURE_FAILED");
    sync();
    if (umount("/captures")) finish("UNMOUNT_FAILED");
    finish("COMPLETE");
}
