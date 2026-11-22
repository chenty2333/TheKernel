/* Private resources for ordinary Linux ABI calls. Only construct what a
 * scenario uses. One child per input keeps descriptor and task state local. */
#include <stddef.h>
#include <stdint.h>
#include <string.h>
#include <sys/epoll.h>
#include <sys/eventfd.h>
#include <sys/timerfd.h>
#include <sys/msg.h>
#include <mqueue.h>
#include <sys/mman.h>
#include <sys/ioctl.h>
#include <sys/sem.h>
#include <sys/shm.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <time.h>

enum { V2_PATH = 1, V2_PIPE = 2, V2_SOCK = 4, V2_CHANNEL = 8, V2_SEED = 16,
       V2_EPOLL = 32, V2_EVENT = 64, V2_TFD = 128, V2_MSG = 256,
       V2_SEM = 512, V2_SHM = 1024, V2_MSG_SEED = 2048, V2_TIMER = 4096,
       V2_WO = 8192, V2_PAGE = 16384, V2_MQ = 32768, V2_MQ_SEED = 65536, V2_RLIMIT = 131072, V2_READY_EVENT = 262144, V2_SECOND_PIPE = 524288 };
struct v2_resources {
    char dir[PATH_MAX], file[PATH_MAX], missing[PATH_MAX], nondir[PATH_MAX];
    char longpath[PATH_MAX+1], dest[PATH_MAX], linkpath[PATH_MAX], emptydir[PATH_MAX];
    _Alignas(max_align_t) unsigned char buf[8192];
    int fd, ro, dfd, pipefd[2], second_pipe[2], closed, sock, channel;
    int wo, epfd, eventfd, ready_eventfd, timerfd, timerid, msgid, semid, shmid;
    unsigned char *page;
    int mq, mqro, mqwo, mq_owned;
    struct rlimit limit;
    char mqname[64];
};
static int v2_path(char *out, const char *dir, const char *leaf) {
    int n = snprintf(out, PATH_MAX, "%s/%s", dir, leaf);
    return n < 0 || n >= PATH_MAX;
}
static int v2_prepare(struct v2_resources *v, int need) {
    v->closed = -1;
    v->msgid = v->shmid = v->semid = -1;
    if ((need & V2_RLIMIT) && getrlimit(RLIMIT_NOFILE,&v->limit)) return -1;
    memset(v->longpath, 'x', PATH_MAX);
    if (need & V2_PATH) {
        char cwd[PATH_MAX];
        if (!getcwd(cwd, sizeof cwd) || v2_path(v->dir, cwd, ".abi-v2-XXXXXX") ||
            !mkdtemp(v->dir) || v2_path(v->dest, v->dir, "dest") ||
            v2_path(v->linkpath, v->dir, "sym") || v2_path(v->emptydir, v->dir, "empty") || v2_path(v->file, v->dir, "regular") ||
            v2_path(v->missing, v->dir, "absent") || v2_path(v->nondir, v->file, "child")) return -1;
        if (symlink("regular", v->linkpath) || mkdir(v->emptydir, 0700)) return -1;
        v->dfd = open(v->dir, O_DIRECTORY | O_RDONLY | O_CLOEXEC);
        v->fd = open(v->file, O_CREAT | O_EXCL | O_RDWR | O_CLOEXEC, 0600);
        v->ro = open(v->file, O_RDONLY | O_CLOEXEC);
        if (v->dfd < 0 || v->fd < 0 || v->ro < 0 || fchdir(v->dfd)) return -1;
        struct stat st;
        if (fstat(v->fd, &st) || (st.st_mode & 07777) != 0600) return -1;
        if ((need & V2_WO) && (v->wo = open(v->file, O_WRONLY | O_CLOEXEC)) < 0) return -1;
    }
    if ((need & V2_PIPE) && pipe2(v->pipefd, O_NONBLOCK | O_CLOEXEC)) return -1;
    if ((need & V2_SECOND_PIPE) && pipe2(v->second_pipe, O_NONBLOCK | O_CLOEXEC)) return -1;
    if (need & V2_SOCK) {
        v->sock = socket(AF_UNIX, SOCK_DGRAM | SOCK_NONBLOCK | SOCK_CLOEXEC, 0);
        if (v->sock < 0) return -1;
    }
    if (need & V2_CHANNEL) {
        int pair[2];
        if (socketpair(AF_UNIX, SOCK_DGRAM | SOCK_NONBLOCK | SOCK_CLOEXEC, 0, pair)) return -1;
        v->channel = pair[0];
        if ((need & V2_SEED) && write(pair[1], "v", 1) != 1) return -1;
    }
    if ((need & V2_EPOLL) && (v->epfd = epoll_create1(EPOLL_CLOEXEC)) < 0) return -1;
    if ((need & V2_EVENT) && (v->eventfd = eventfd(0, EFD_NONBLOCK | EFD_CLOEXEC)) < 0) return -1;
    if ((need & V2_READY_EVENT) && (v->ready_eventfd = eventfd(1, EFD_NONBLOCK | EFD_CLOEXEC)) < 0) return -1;
    if ((need & V2_TFD) && (v->timerfd = timerfd_create(CLOCK_MONOTONIC, TFD_NONBLOCK | TFD_CLOEXEC)) < 0) return -1;
    if (need & V2_TIMER) {
        struct sigevent ev = {.sigev_notify = SIGEV_NONE};
        if (syscall(SYS_timer_create,CLOCK_MONOTONIC,&ev,&v->timerid)) return -1;
    }
    if (need & V2_MSG) {
        if ((v->msgid = msgget(IPC_PRIVATE,0600)) < 0) return -1;
        const struct { long type; char bytes[2]; } msg = {1, {'o','k'}};
        if ((need & V2_MSG_SEED) && msgsnd(v->msgid,&msg,sizeof msg.bytes,IPC_NOWAIT)) return -1;
    }
    if (need & V2_SEM) {
        if ((v->semid = semget(IPC_PRIVATE,1,0600)) < 0 ||
            semctl(v->semid,0,SETVAL,0) < 0 || semctl(v->semid,0,GETVAL) != 0) return -1;
    }
    if ((need & V2_SHM) && (v->shmid = shmget(IPC_PRIVATE,4096,0600)) < 0) return -1;
    if ((need & V2_PAGE) &&
        (v->page = mmap(NULL,4096,PROT_READ|PROT_WRITE,MAP_PRIVATE|MAP_ANONYMOUS,-1,0)) == MAP_FAILED) return -1;
    if (need & V2_MQ) {
        struct mq_attr attr = {.mq_maxmsg=4,.mq_msgsize=8};
        snprintf(v->mqname,sizeof v->mqname,"abi-v2-%ld",(long)getpid());
        v->mq = syscall(SYS_mq_open,v->mqname,O_CREAT|O_EXCL|O_RDWR|O_NONBLOCK,0600,&attr);
        if (v->mq < 0) return -1;
        v->mq_owned = 1;
        v->mqro = syscall(SYS_mq_open,v->mqname,O_RDONLY|O_NONBLOCK,0,NULL);
        v->mqwo = syscall(SYS_mq_open,v->mqname,O_WRONLY|O_NONBLOCK,0,NULL);
        if (v->mqro < 0 || v->mqwo < 0 ||
            ((need & V2_MQ_SEED) && syscall(SYS_mq_timedsend,v->mq,"ok",2,0,NULL))) return -1;
    }
    return 0;
}
static int v2_release_ipc(const struct v2_resources *v) {
    int failed = 0;
    if (v->msgid >= 0 && msgctl(v->msgid,IPC_RMID,NULL)) failed = 1;
    if (v->semid >= 0 && semctl(v->semid,0,IPC_RMID)) failed = 1;
    if (v->shmid >= 0 && shmctl(v->shmid,IPC_RMID,NULL)) failed = 1;
    if (v->mq_owned && syscall(SYS_mq_unlink,v->mqname) && errno != ENOENT) failed = 1;
    return failed ? -1 : 0;
}
static int v2_cleanup(const struct v2_resources *v) {
    if (v2_release_ipc(v)) return -1;
    if (!v->dir[0]) return 0;
    if (unlink(v->file) && errno != ENOENT) return -1;
    if (unlink(v->missing) && errno != ENOENT) return -1;
    if (unlink(v->linkpath) && errno != ENOENT) return -1;
    if (rmdir(v->emptydir) && errno != ENOENT) return -1;
    if (unlink(v->dest) && errno != ENOENT && rmdir(v->dest)) return -1;
    return rmdir(v->dir);
}
