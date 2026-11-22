/* Private Linux initramfs carrier; no ABI judgments are made in this file. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <sys/mount.h>
#include <sys/reboot.h>
#include <sys/wait.h>
#include <unistd.h>

static int specimen(void)
{
    const pid_t child = fork();
    if (child < 0)
        return 125;
    if (child == 0) {
        if (chdir("/work") < 0)
            _exit(125);
        execl("/evaluator", "evaluator", (char *)NULL);
        _exit(126);
    }
    int status;
    pid_t result;
    do {
        result = waitpid(child, &status, 0);
    } while (result < 0 && errno == EINTR);
    if (result < 0 || !WIFEXITED(status))
        return 125;
    return WEXITSTATUS(status);
}

int main(void)
{
    /* If console was already open at boot, open the slots again explicitly;
       do not use dup3 while setting up transport. */
    if (mount("devtmpfs", "/dev", "devtmpfs", 0, NULL) != 0 && errno != EBUSY)
        return 125;
    for (int i = 0; i < 3; ++i) {
        close(i);
        if (open("/dev/console", O_RDWR) != i)
            return 125;
    }
    const int result = specimen();
    printf("TK_ABI_INDEPENDENT_CARRIER_V1\tEXIT\t%d\n", result);
    fflush(stdout);
    return reboot(RB_POWER_OFF) == 0 ? 0 : 125;
}
