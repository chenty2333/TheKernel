/* Amalgamated by generate_errno.py --controls after errno_fixture.h. */
#include <sys/stat.h>

static int same_inode(const struct stat *a, const struct stat *b) {
    return a->st_dev == b->st_dev && a->st_ino == b->st_ino;
}

static const char *control_wait(void) {
    struct wait_signal_state state;
    if (prepare_wait_signal(&state)) return "could not seed a pending blocked signal";

    const long rc = syscall(SYS_rt_sigtimedwait, &wait_sigset, NULL, zero_time, 8);
    const int consumed = check_wait_pending(0) == 0;
    if (restore_wait_signal(&state)) return "could not restore signal state";
    if (rc != SIGUSR1 || !consumed) return "wait did not return and consume the seeded signal";

    struct sigaction action;
    sigset_t mask;
    if (sigaction(SIGUSR1, NULL, &action) || sigprocmask(SIG_BLOCK, NULL, &mask))
        return "could not inspect the restored signal state";
    const int siginfo = state.disposition.sa_flags & SA_SIGINFO;
    if ((action.sa_flags & SA_SIGINFO) != siginfo ||
        (siginfo ? action.sa_sigaction != state.disposition.sa_sigaction
                 : action.sa_handler != state.disposition.sa_handler) ||
        sigismember(&mask, SIGUSR1) != sigismember(&state.mask, SIGUSR1))
        return "signal handler or blocked state changed";
    return NULL;
}

static const char *control_table(void) {
    struct rlimit before, after;
    if (getrlimit(RLIMIT_NOFILE, &before)) return "could not read the initial descriptor limit";
    const int bound = before.rlim_cur < 32 ? (int)before.rlim_cur : 32;
    int saved[32];
    for (int slot = 0; slot < bound; slot++) {
        saved[slot] = fcntl(slot, F_GETFD);
        if (saved[slot] < 0 && errno != EBADF) return "could not check an initial descriptor slot";
    }

    const char *error = NULL;
    if (prepare_fds(1)) {
        error = "could not reach a verified full descriptor table";
    } else if (count == 0) {
        error = "no fixture-owned descriptor to open a hole below the limit";
    } else {
        const int hole = filled[count - 1];
        if (close(hole)) {
            error = "could not open a hole in the descriptor table";
        } else {
            count--;
            if (fcntl(hole, F_GETFD) != -1 || errno != EBADF) {
                error = "closed slot is not independently confirmed free";
            } else if (syscall(SYS_dup, STDOUT_FILENO) != hole) {
                error = "dup did not refill the independently confirmed hole";
            } else {
                filled[count++] = hole;
                if (fcntl(hole, F_GETFD) < 0) error = "refilled slot is not independently confirmed open";
            }
        }
    }
    if (restore_fds() || getrlimit(RLIMIT_NOFILE, &after) ||
        before.rlim_cur != after.rlim_cur || before.rlim_max != after.rlim_max)
        return "could not restore the original descriptor limit";
    if (error) return error;
    for (int slot = 0; slot < bound; slot++) {
        const int flags = fcntl(slot, F_GETFD);
        if (flags != saved[slot] || (flags < 0 && errno != EBADF))
            return "original descriptor slots were not restored";
    }
    return NULL;
}

static const char *control_pipe(void) {
    int pipe_fds[2] = {-1, -1};
    if (pipe(pipe_fds)) return "could not open a private pipe";
    const char *error = NULL;
    const int reader = pipe_fds[0], writer = pipe_fds[1];
    struct stat read_end, write_end;
    const int rflags = fcntl(reader, F_GETFL), wflags = fcntl(writer, F_GETFL);
    if (reader <= STDERR_FILENO || writer <= STDERR_FILENO || reader == writer ||
        rflags < 0 || wflags < 0 ||
        fstat(reader, &read_end) || fstat(writer, &write_end) ||
        !S_ISFIFO(read_end.st_mode) || !S_ISFIFO(write_end.st_mode) || !same_inode(&read_end, &write_end) ||
        (rflags & O_ACCMODE) != O_RDONLY || (wflags & O_ACCMODE) != O_WRONLY) {
        error = "the pipe ends did not have the expected read/write modes";
    } else if (fcntl(reader, F_SETFL, rflags | O_NONBLOCK) ||
               fcntl(writer, F_SETFL, wflags | O_NONBLOCK)) {
        error = "could not make the private pipe I/O nonblocking";
    } else {
        const int read_status = fcntl(reader, F_GETFL);
        const int write_status = fcntl(writer, F_GETFL);
        char byte = 0;
        if (read_status < 0 || write_status < 0 ||
            !(read_status & O_NONBLOCK) || !(write_status & O_NONBLOCK)) {
            error = "nonblocking state was not retained";
        } else if (write(writer, "x", 1) != 1 || read(reader, &byte, 1) != 1 || byte != 'x') {
            error = "the private pipe did not transfer the test byte";
        }
    }
    if (close_pair(pipe_fds)) return "could not close both ends of the private pipe";
    return error;
}

static const char *control_pwrite(void) {
    char path[] = ".errno-control-file.XXXXXX";
    const int fd = mkstemp(path);
    if (fd < 0) return "could not open a private regular file";
    struct stat by_fd, by_name;
    const int private_file = fd > STDERR_FILENO && !fstat(fd, &by_fd) && !lstat(path, &by_name) &&
                             S_ISREG(by_fd.st_mode) && same_inode(&by_fd, &by_name);
    if (unlink(path) || !private_file) {
        if (fd > STDERR_FILENO) close(fd);
        return "could not verify and unlink the private regular file";
    }
    char readback = 0;
    const int correct =
        lseek(fd, 7, SEEK_SET) == 7 &&
        syscall(SYS_pwrite64, fd, "x", 1UL, 0L) == 1 &&
        lseek(fd, 0, SEEK_CUR) == 7 &&
        syscall(SYS_pread64, fd, &readback, 1UL, 0L) == 1 && readback == 'x';
    if (close(fd)) return "could not close the private regular file";
    if (!correct) return "positioned I/O did not transfer the byte without moving the file position";
    return control_pipe();
}

static const char *control_fchdir(void) {
    const int original_fd = open(".", O_RDONLY | O_DIRECTORY | O_CLOEXEC);
    if (original_fd < 0) return "could not open the original directory";
    char path[] = ".errno-control-dir.XXXXXX";
    if (!mkdtemp(path)) {
        close(original_fd);
        return "could not make a private directory";
    }

    const int private_fd = openat(original_fd, path, O_RDONLY | O_DIRECTORY | O_CLOEXEC);
    struct stat original, target, seen;
    const char *error = NULL;
    if (private_fd < 0 || fstat(original_fd, &original) || fstat(private_fd, &target) ||
        !S_ISDIR(original.st_mode) || !S_ISDIR(target.st_mode) || same_inode(&original, &target)) {
        error = "could not independently identify two different directories";
    } else {
        if (syscall(SYS_fchdir, private_fd) || stat(".", &seen) || !same_inode(&target, &seen))
            error = "fchdir did not select the private directory";
        if (syscall(SYS_fchdir, original_fd) || stat(".", &seen) || !same_inode(&original, &seen))
            error = "fchdir did not restore the original working directory";
    }
    /* Cleanup is relative to the saved directory fd even on a bad restore. */
    if (private_fd >= 0 && close(private_fd)) error = "could not close the private directory fd";
    if (unlinkat(original_fd, path, AT_REMOVEDIR)) error = "could not remove the private directory";
    if (close(original_fd)) error = "could not close the original directory fd";
    return error;
}

int main(void) {
    for (int fd = 0; fd <= STDERR_FILENO; fd++) {
        if (fcntl(fd, F_GETFD) < 0) {
            fprintf(stderr, "errno-controls: expected standard descriptors open\n");
            return EXIT_FAILURE;
        }
    }
    static const struct {
        const char *label;
        const char *(*check)(void);
    } controls[] = {
        {"rt_sigtimedwait", control_wait},
        {"fd_table", control_table},
        {"pwrite64", control_pwrite},
        {"fchdir", control_fchdir},
    };
    for (size_t i = 0; i < sizeof(controls) / sizeof(controls[0]); i++) {
        const char *error = controls[i].check();
        if (error) fprintf(stderr, "errno-controls %s: %s\n", controls[i].label, error);
        if (printf("ERRNO_CONTROL %s %s\n", controls[i].label, error ? "fail" : "pass") < 0 || error)
            return EXIT_FAILURE;
    }
    if (puts("ERRNO_CONTROLS_COMPLETE") == EOF || fflush(stdout) == EOF) return EXIT_FAILURE;
    return EXIT_SUCCESS;
}
