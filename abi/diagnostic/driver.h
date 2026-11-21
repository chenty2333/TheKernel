/* Included only in the diagnostic copies of the fixed generated programs. */
#include <sys/stat.h>
#include <time.h>

struct diag_case {
    const char *label;
    int (*run)(void);
};

static int diag_record(FILE *stream, size_t index, const char *label, const char *kind, int value, int status) {
    return fprintf(stream, "DIAG_CASE %04zu %s %s=%d wait=%d\n", index, label, kind, value, status) < 0 ||
           fflush(stream) == EOF;
}

/* This supervisor may signal only the exact child it just forked, and always
 * reaps it before continuing. An outer guest watchdog is still required. */
static int diag_wait(pid_t child, struct timespec deadline, int *status, int *timed_out) {
    const struct timespec tick = {.tv_nsec = 2000000};
    for (;;) {
        pid_t reaped = waitpid(child, status, WNOHANG);
        if (reaped == child) return 0;
        if (reaped < 0) {
            if (errno == EINTR) continue;
            return -1;
        }
        struct timespec now;
        if (clock_gettime(CLOCK_MONOTONIC, &now) < 0) {
            *timed_out = -1;
            break;
        }
        if (now.tv_sec > deadline.tv_sec ||
            (now.tv_sec == deadline.tv_sec && now.tv_nsec >= deadline.tv_nsec)) {
            *timed_out = 1;
            break;
        }
        if (nanosleep(&tick, NULL) < 0 && errno != EINTR) {
            *timed_out = -1;
            break;
        }
    }
    if (kill(child, SIGKILL) < 0 && errno != ESRCH) return -1;
    pid_t reaped;
    do {
        reaped = waitpid(child, status, 0);
    } while (reaped < 0 && errno == EINTR);
    return reaped == child ? 0 : -1;
}

static void diag_child(int (*run)(void), int directory, int ledger, int out, int err) {
    if (close(directory) || close(ledger) || dup2(out, STDOUT_FILENO) < 0 ||
        dup2(err, STDERR_FILENO) < 0 || close(out) || close(err))
        _exit(125);
    int result = run();
    int failed = ferror(stdout) || ferror(stderr);
    if (fclose(stdout) == EOF) failed = 1;
    if (fclose(stderr) == EOF) failed = 1;
    /* Closing C streams checks pending writes and the capture descriptors. */
    _exit(failed ? 125 : result);
}

static int diag_run(int argc, char **argv, const struct diag_case *cases, size_t count) {
    if (argc != 2) {
        fprintf(stderr, "usage: %s NEW_CAPTURE_DIRECTORY\n", argv[0]);
        return 2;
    }
    for (int fd = 0; fd <= STDERR_FILENO; fd++) {
        if (fcntl(fd, F_GETFD) < 0) {
            fprintf(stderr, "diagnostic: standard descriptors must be open\n");
            return 2;
        }
    }
    if (mkdir(argv[1], 0700) < 0) { perror("create diagnostic capture directory"); return 2; }
    int directory = open(argv[1], O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC);
    if (directory < 0) { perror("open diagnostic capture directory"); return 2; }
    int ledger = openat(directory, "status", O_CREAT | O_EXCL | O_WRONLY | O_CLOEXEC, 0600);
    if (ledger < 0) { perror("open diagnostic status"); return 2; }
    FILE *stream = fdopen(ledger, "w");
    if (!stream) { perror("fdopen diagnostic status"); return 2; }

    int failed = 0;
    for (size_t i = 0; i < count; i++) {
        char name[40];
        int rendered = snprintf(name, sizeof(name), "%04zu.stdout", i);
        if (rendered < 0 || (size_t)rendered >= sizeof(name)) return 2;
        int out = openat(directory, name, O_CREAT | O_EXCL | O_WRONLY | O_CLOEXEC, 0600);
        if (out < 0) { perror("open diagnostic stdout"); return 2; }
        rendered = snprintf(name, sizeof(name), "%04zu.stderr", i);
        if (rendered < 0 || (size_t)rendered >= sizeof(name)) return 2;
        int err = openat(directory, name, O_CREAT | O_EXCL | O_WRONLY | O_CLOEXEC, 0600);
        if (err < 0) { perror("open diagnostic stderr"); return 2; }
        struct timespec deadline;
        if (clock_gettime(CLOCK_MONOTONIC, &deadline) < 0) {
            perror("diagnostic monotonic clock");
            return 2;
        }
        deadline.tv_sec += 5;
        pid_t child = fork();
        if (!child) diag_child(cases[i].run, directory, ledger, out, err);
        int fork_errno = errno;
        int close_error = close(out) < 0;
        if (close(err) < 0) close_error = 1;

        const char *kind;
        int value, status = -1, timed_out = 0;
        if (child < 0) {
            kind = "fork-error";
            value = fork_errno;
        } else if (diag_wait(child, deadline, &status, &timed_out)) {
            perror("diagnostic wait or reap");
            return 2; /* No claim of completeness after losing a child's status. */
        } else if (timed_out != 0 || close_error) {
            if (timed_out > 0 && WIFSIGNALED(status)) {
                kind = "timeout";
                value = WTERMSIG(status);
            } else {
                kind = "transport-error";
                value = 1;
            }
        } else if (WIFEXITED(status)) {
            kind = "exit";
            value = WEXITSTATUS(status);
            if (diag_record(stream, i, cases[i].label, kind, value, status)) return 2;
            if (value) failed = 1;
            continue;
        } else if (WIFSIGNALED(status)) {
            kind = "signal";
            value = WTERMSIG(status);
        } else {
            kind = "transport-error";
            value = 1;
        }
        failed = 1;
        if (diag_record(stream, i, cases[i].label, kind, value, status)) return 2;
    }
    int result = fprintf(stream, "DIAG_COMPLETE %zu\n", count) < 0;
    if (fclose(stream) == EOF) result = 1;
    if (close(directory) < 0) result = 1;
    return result ? 2 : failed;
}
