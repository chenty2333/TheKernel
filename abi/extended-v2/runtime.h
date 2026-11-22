/* Private resources for ordinary Linux ABI calls. Only construct what a
 * scenario uses. One child per input keeps descriptor and task state local. */
#include <stddef.h>
#include <stdint.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <time.h>

enum { V2_PATH = 1, V2_PIPE = 2, V2_SOCK = 4, V2_CHANNEL = 8, V2_SEED = 16 };
struct v2_resources {
    char dir[PATH_MAX], file[PATH_MAX], missing[PATH_MAX], nondir[PATH_MAX];
    char longpath[PATH_MAX+1], dest[PATH_MAX], linkpath[PATH_MAX], emptydir[PATH_MAX];
    _Alignas(max_align_t) unsigned char buf[8192];
    int fd, ro, dfd, pipefd[2], closed, sock, channel;
};
static int v2_path(char *out, const char *dir, const char *leaf) {
    int n = snprintf(out, PATH_MAX, "%s/%s", dir, leaf);
    return n < 0 || n >= PATH_MAX;
}
static int v2_prepare(struct v2_resources *v, int need) {
    v->closed = -1;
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
    }
    if ((need & V2_PIPE) && pipe2(v->pipefd, O_NONBLOCK | O_CLOEXEC)) return -1;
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
    return 0;
}
static int v2_cleanup(const struct v2_resources *v) {
    if (!v->dir[0]) return 0;
    if (unlink(v->file) && errno != ENOENT) return -1;
    if (unlink(v->missing) && errno != ENOENT) return -1;
    if (unlink(v->linkpath) && errno != ENOENT) return -1;
    if (rmdir(v->emptydir) && errno != ENOENT) return -1;
    if (unlink(v->dest) && errno != ENOENT && rmdir(v->dest)) return -1;
    return rmdir(v->dir);
}
