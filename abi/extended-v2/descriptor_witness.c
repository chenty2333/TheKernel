/* Linux-only counterfactuals for the descriptor fixture's neutral operands. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/syscall.h>
#include <sys/uio.h>
#include <unistd.h>

static int observe(const char *label, long rc)
{
    const int error = rc < 0 ? errno : 0;
    return printf("ERRNO_OBS %s rc=%ld errno=%d\n", label, rc, error) < 0;
}

int main(void)
{
    char path[] = ".v2-descriptor-XXXXXX";
    int in[2] = {-1, -1}, out[2] = {-1, -1};
    int file = -1, failed = 1;
    unsigned char byte = 0;
    struct iovec iov = {.iov_base = &byte, .iov_len = sizeof(byte)};

    if (setvbuf(stdout, NULL, _IONBF, 0))
        return 2;
    file = mkstemp(path);
    if (file < 0 || pipe2(in, O_NONBLOCK | O_CLOEXEC) ||
        pipe2(out, O_NONBLOCK | O_CLOEXEC)) {
        perror("prepare private descriptor witness");
        goto cleanup;
    }

    /* Keep both pipe peers open but empty throughout; no read can block. */
    if (observe("readv:EMPTY_PIPE_READER", syscall(SYS_readv, in[0], &iov, 1)) ||
        observe("readv:REGULAR_RDWR_EOF", syscall(SYS_readv, file, &iov, 1)) ||
        observe("sendfile:PIPE_TO_REGULAR_ZERO", syscall(SYS_sendfile, file, in[0], NULL, (size_t)0)) ||
        observe("sendfile:PIPE_TO_PIPE_ZERO", syscall(SYS_sendfile, out[1], in[0], NULL, (size_t)0)))
        goto cleanup;
    failed = 0;

cleanup:
    if (file >= 0) {
        if (close(file))
            failed = 1;
        if (unlink(path))
            failed = 1;
    }
    for (int i = 0; i < 2; i++) {
        if (in[i] >= 0 && close(in[i]))
            failed = 1;
        if (out[i] >= 0 && close(out[i]))
            failed = 1;
    }
    if (failed)
        return 2;
    return puts("ERRNO_COMPLETE") == EOF || fflush(stdout) == EOF;
}
