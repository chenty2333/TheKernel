/* Linux-only fixture counterscenarios; not scored as model conditions. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/eventfd.h>
#include <sys/syscall.h>
#include <unistd.h>
static void observe(const char *label, long rc) {
    const int e = rc < 0 ? errno : 0;
    printf("ERRNO_OBS %s rc=%ld errno=%d\n", label, rc, e);
}
int main(void) {
    int counter = eventfd(0, EFD_NONBLOCK);
    if (counter < 0) return 2;
    unsigned long word = 1;
    observe("read:EMPTY_COUNTER_NORMAL_SIZE",read(counter,&word,sizeof(word)));
    word = 1;
    if (write(counter,&word,sizeof(word)) != sizeof(word)) return 2;
    observe("read:SEEDED_COUNTER_NORMAL_SIZE",read(counter,&word,sizeof(word)));
    if (close(counter)) return 2;
    char path[] = ".v2-getattr-XXXXXX";
    int fd = mkstemp(path);
    if (fd < 0) return 2;
    unsigned long attr[3] = {0};
    observe("file_getattr:ORDINARY_SCRATCH_PROVIDER",syscall(468,AT_FDCWD,path,attr,sizeof attr,0));
    if (close(fd) || unlink(path)) return 2;
    return puts("ERRNO_COMPLETE") == EOF || fflush(stdout) == EOF;
}
