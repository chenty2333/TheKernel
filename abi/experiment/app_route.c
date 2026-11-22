/* Bounded, evaluator-only x86_64 syscall observation of the seven stock apps.
 * This traces only its own fork tree. It never attaches to a supplied PID,
 * writes tracee state, or uses a pipe, descriptor duplicate, or target syscall.
 */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/ptrace.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <unistd.h>

#define SYSINFO_REQUEST 0x420e
#define ARCH_X86_64 0xc000003eU
#define ENTRY_INFO 1
#define EXIT_INFO 2
#define MAX_TASKS 64
#define MAX_RECORDS 192
#define WORK "/opt/round4-app-judge"

/* The native Linux PTRACE_GET_SYSCALL_INFO active-field ABI. */
struct sysinfo {
    uint8_t operation, zero[3];
    uint32_t arch;
    uint64_t ip, sp;
    union {
        struct {
            uint64_t nr, args[6];
        } entry;
        struct {
            int64_t value;
            uint8_t error;
        } exit;
    };
};

struct task {
    pid_t tid;
    bool initial;
    bool pending;
    bool start_exec;
    bool release_path;
    bool body_marker;
    uint64_t nr;
    int32_t a, b;
};

static long observe(int request, pid_t tid, uintptr_t addr, uintptr_t data) {
    return ptrace(request, tid, (void *)addr, (void *)data);
}

static bool read_word(pid_t tid, uintptr_t addr, unsigned long *word) {
    errno = 0;
    long value = observe(PTRACE_PEEKDATA, tid, addr, 0);
    if (value == -1 && errno)
        return false;
    *word = (unsigned long)value;
    return true;
}

/* Read only a bounded exec argument or the deployment pathname; return no
 * memory bytes in the transcript. Align reads so a NUL at a page end is safe. */
static bool read_text(pid_t tid, uintptr_t addr, char *text, size_t size) {
    unsigned long word = 0;
    for (size_t i = 0; i < size && addr + i >= addr; i++) {
        size_t offset = (addr + i) % sizeof(word);
        if ((i == 0 || offset == 0) && !read_word(tid, addr + i - offset, &word))
            return false;
        text[i] = (char)(word >> (offset * 8));
        if (text[i] == '\0')
            return true;
    }
    return false;
}

static bool is_text(pid_t tid, uintptr_t addr, const char *exact) {
    char actual[96];
    return read_text(tid, addr, actual, sizeof(actual)) && !strcmp(actual, exact);
}

static bool is_arg(pid_t tid, uintptr_t args, unsigned index, const char *exact) {
    unsigned long pointer;
    return read_word(tid, args + index * sizeof(pointer), &pointer) && is_text(tid, pointer, exact);
}

static bool release_path(const char *path) {
    const char base[] = "/run/app-release.";
    if (strncmp(path, base, sizeof(base) - 1))
        return false;
    const char *part = path + sizeof(base) - 1;
    const char *sep = strchr(part, '/');
    return sep && sep != part && !strcmp(sep, "/current");
}

static bool deployment_path(pid_t tid, uintptr_t addr) {
    char path[96];
    return read_text(tid, addr, path, sizeof(path)) && release_path(path);
}

static bool app_exec(pid_t tid, const struct sysinfo *info, const char *name) {
    uintptr_t file = info->entry.args[0], args = info->entry.args[1];
    if (!strcmp(name, "catalog-pipeline"))
        return is_text(tid, file, "/bin/busybox") &&
               is_arg(tid, args, 1, "sh") && is_arg(tid, args, 2, "-c");
    if (!strcmp(name, "active-release"))
        return is_text(tid, file, "/bin/busybox") && is_arg(tid, args, 1, "readlink");
    return is_text(tid, file, "/usr/bin/python3") &&
           is_arg(tid, args, 1, "-IB") && is_arg(tid, args, 2, WORK "/app_trace_start.py") &&
           is_arg(tid, args, 3, name);
}

static bool target(uint64_t nr) {
    switch (nr) {
    case SYS_pipe: case SYS_pipe2: case SYS_dup2: case SYS_dup3:
    case SYS_readlink: case SYS_readlinkat: case SYS_eventfd: case SYS_eventfd2:
    case SYS_rt_sigpending: case SYS_getrusage: case SYS_timerfd_create: case SYS_getitimer:
        return true;
    default:
        return false;
    }
}

static struct task *find_task(struct task *tasks, pid_t tid) {
    struct task *free_slot = NULL;
    for (unsigned i = 0; i < MAX_TASKS; i++) {
        if (tasks[i].tid == tid)
            return &tasks[i];
        if (!tasks[i].tid && !free_slot)
            free_slot = &tasks[i];
    }
    if (free_slot)
        *free_slot = (struct task){.tid = tid, .initial = true};
    return free_slot;
}

static int follow(FILE *out, pid_t leader, const char *name, int *result) {
    const uintptr_t options = PTRACE_O_TRACESYSGOOD | PTRACE_O_TRACEFORK |
        PTRACE_O_TRACEVFORK | PTRACE_O_TRACECLONE | PTRACE_O_TRACEEXEC | PTRACE_O_EXITKILL;
    struct task tasks[MAX_TASKS] = {{.tid = leader}};
    bool started = false, ended = false, launched = false;
    bool python = strcmp(name, "catalog-pipeline") && strcmp(name, "active-release");
    char marker[64];
    snprintf(marker, sizeof(marker), "TK_APP_BODY:%s", name);
    unsigned records = 0;
    int first;
    if (waitpid(leader, &first, 0) != leader || !WIFSTOPPED(first) || WSTOPSIG(first) != SIGSTOP ||
        observe(PTRACE_SETOPTIONS, leader, 0, options) || observe(PTRACE_SYSCALL, leader, 0, 0))
        return -1;
    fprintf(out, "APPROUTE 3 %d\n", leader);
    for (;;) {
        int status;
        pid_t tid = waitpid(-1, &status, __WALL);
        if (tid < 0) {
            if (errno == EINTR)
                continue;
            if (errno == ECHILD && ended) {
                fprintf(out, "END %d\n", *result);
                return 0;
            }
            return -1;
        }
        struct task *t = find_task(tasks, tid);
        if (!t)
            return -1;
        if (WIFEXITED(status) || WIFSIGNALED(status)) {
            if (tid == leader) {
                ended = true;
                *result = WIFEXITED(status) ? WEXITSTATUS(status) : -WTERMSIG(status);
            }
            t->tid = 0;
            continue;
        }
        if (!WIFSTOPPED(status))
            return -1;
        int sig = WSTOPSIG(status);
        unsigned event = (unsigned)status >> 16;
        int deliver = 0;
        if (sig == (SIGTRAP | 0x80) && !event) {
            struct sysinfo info = {0};
            long size = observe(SYSINFO_REQUEST, tid, sizeof(info), (uintptr_t)&info);
            if (size < 24 || info.arch != ARCH_X86_64)
                return -1;
            if (info.operation == ENTRY_INFO && size >= 80) {
                t->nr = info.entry.nr;
                t->pending = true;
                t->start_exec = !launched && tid == leader && t->nr == SYS_execve && app_exec(tid, &info, name);
                t->body_marker = python && launched && !started && tid == leader &&
                    t->nr == SYS_write && (int32_t)info.entry.args[0] == -1 &&
                    info.entry.args[2] == strlen(marker) && is_text(tid, info.entry.args[1], marker);
                t->a = t->b = 0;
                if (t->nr == SYS_dup2 || t->nr == SYS_dup3) {
                    t->a = (int32_t)info.entry.args[0];
                    t->b = (int32_t)info.entry.args[1];
                }
                t->release_path = tid == leader && !strcmp(name, "active-release") &&
                    (t->nr == SYS_readlink || t->nr == SYS_readlinkat) &&
                    deployment_path(tid, info.entry.args[t->nr == SYS_readlinkat]);
            } else if (info.operation == EXIT_INFO && size >= 33) {
                if (t->pending && t->body_marker && info.exit.value == -EBADF) {
                    fprintf(out, "START %d\n", leader);
                    started = true;
                }
                if (t->pending && target(t->nr)) {
                    if (records++ == MAX_RECORDS)
                        return -1;
                    fprintf(out, "CALL %d %llu %lld %d %d %d\n", tid, (unsigned long long)t->nr,
                            (long long)info.exit.value, t->a, t->b, t->release_path);
                }
                t->pending = false;
                t->start_exec = false;
            } else {
                return -1;
            }
        } else if (sig == SIGTRAP && event) {
            if (event == PTRACE_EVENT_EXEC && t->start_exec && tid == leader && !launched) {
                launched = true;
                if (!python) {
                    fprintf(out, "START %d\n", leader);
                    started = true;
                }
            } else if (event != PTRACE_EVENT_EXEC && event != PTRACE_EVENT_FORK &&
                       event != PTRACE_EVENT_VFORK && event != PTRACE_EVENT_CLONE) {
                return -1;
            }
        } else if (!(t->initial && sig == SIGSTOP)) {
            deliver = sig;
        }
        t->initial = false;
        if (observe(PTRACE_SYSCALL, tid, 0, (uintptr_t)deliver))
            return -1;
    }
}

static bool allowed(const char *name) {
    static const char *const names[] = {
        "catalog-pipeline", "active-release", "handoff-queue", "deferred-reload",
        "batch-accounting", "poll-timer", "watchdog-budget",
    };
    for (size_t i = 0; i < sizeof(names) / sizeof(*names); i++)
        if (!strcmp(name, names[i]))
            return true;
    return false;
}

int main(int argc, char **argv) {
    if (argc < 3 || !allowed(argv[1]))
        return 125;
    bool active_release = !strcmp(argv[1], "active-release");
    if (argc != (active_release ? 4 : 3) || (active_release && !release_path(argv[3])))
        return 125;
    int fd = open(argv[2], O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC, 0600);
    FILE *out = fd >= 0 ? fdopen(fd, "w") : NULL;
    if (!out) {
        perror("app route ledger");
        return 125;
    }
    pid_t leader = fork();
    if (leader == 0) {
        if (observe(PTRACE_TRACEME, 0, 0, 0) || raise(SIGSTOP))
            _exit(125);
        if (active_release)
            execl("/bin/busybox", "/bin/busybox", "readlink", argv[3], (char *)NULL);
        else if (!strcmp(argv[1], "catalog-pipeline"))
            execl("/bin/busybox", "/bin/busybox", "sh", WORK "/workload.sh", argv[1], (char *)NULL);
        else
            execl("/usr/bin/python3", "/usr/bin/python3", "-IB", WORK "/app_trace_start.py",
                  argv[1], (char *)NULL);
        _exit(126);
    }
    int result = 125;
    if (leader < 0 || follow(out, leader, argv[1], &result)) {
        if (leader > 0)
            kill(leader, SIGKILL);
        fprintf(stderr, "bounded app route observer failed\n");
        return 125;
    }
    if (fclose(out))
        return 125;
    if (result < 0) {
        int sig = -result;
        signal(sig, SIG_DFL);
        raise(sig);
        return 125;
    }
    return result;
}
