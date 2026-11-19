#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <sched.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <unistd.h>

#ifndef SYS_listns
#define SYS_listns 470
#endif
#define NS_GET_ID_WIRE _IOR(0xb7, 13, uint64_t)
#define NS_GET_MNTNS_ID_WIRE _IOR(0xb7, 5, uint64_t)

struct listns_request {
    uint32_t size;
    uint32_t spare;
    uint64_t after;
    uint32_t types;
    uint32_t spare2;
    uint64_t owner;
};

static const char *case_name = "listns.raw-differential";
static int failed;

static void check(const char *name, int good)
{
    if (!good) {
        fprintf(stderr, "THEKERNEL_LISTNS_FAIL %s errno=%d\n", name, errno);
        failed = 1;
    } else {
        printf("THEKERNEL_ABI_ASSERT %s %s pass\n", case_name, name);
    }
}

static long list(const void *request, uint64_t *ids, size_t count, unsigned flags)
{
    return syscall(SYS_listns, request, ids, count, flags);
}

#define EXPECT_ERR(name, call, error) do { \
    errno = 0; long rc = (call); check((name), rc == -1 && errno == (error)); \
} while (0)

static int contains(const uint64_t *ids, long count, uint64_t id)
{
    for (long i = 0; i < count; ++i)
        if (ids[i] == id)
            return 1;
    return 0;
}

static int ns_id(const char *path, uint64_t *id)
{
    int fd = open(path, O_RDONLY | O_CLOEXEC);
    if (fd == -1)
        return -1;
    int rc = ioctl(fd, NS_GET_ID_WIRE, id);
    close(fd);
    return rc;
}

static void check_fd_lifetime(void)
{
    int p[2], fd = -1, status;
    char ack, path[64];
    uint64_t id = 0, listed = 0;
    if (pipe(p) < 0) {
        check("nsfd-retains-dead-task-namespace", 0);
        return;
    }
    pid_t pid = fork();
    if (pid == 0) {
        close(p[0]);
        if (unshare(CLONE_NEWUTS) == 0 && write(p[1], "y", 1) == 1)
            pause();
        _exit(1);
    }
    close(p[1]);
    if (pid > 0 && read(p[0], &ack, 1) == 1) {
        snprintf(path, sizeof(path), "/proc/%ld/ns/uts", (long)pid);
        fd = open(path, O_RDONLY | O_CLOEXEC);
        if (fd >= 0 && ioctl(fd, NS_GET_ID_WIRE, &id) < 0)
            id = 0;
    }
    close(p[0]);
    if (pid > 0) {
        kill(pid, SIGKILL);
        waitpid(pid, &status, 0);
    }
    if (fd < 0 || id == 0) {
        if (fd >= 0) close(fd);
        check("nsfd-retains-dead-task-namespace", 0);
        return;
    }
    struct listns_request req = {
        .size = sizeof(req), .types = CLONE_NEWUTS, .after = id - 1,
    };
    check("nsfd-retains-dead-task-namespace", list(&req, &listed, 1, 0) == 1 && listed == id);
    close(fd);
    listed = 0;
    long n = list(&req, &listed, 1, 0);
    check("closed-nsfd-releases-namespace",
          (n == -1 && errno == ENOENT) || (n >= 0 && listed != id));
}

int main(void)
{
    static const char *names[] = { "ipc", "uts", "user", "pid", "cgroup", "time", "net", "mnt" };
    uint64_t ids[512], current_ids[8] = {0}, one = 0;
    struct listns_request req = { .size = sizeof(req) };
    int matched = 1, ordered = 1;
    printf("THEKERNEL_ABI_CASE %s\n", case_name);
    long n = list(&req, ids, sizeof(ids) / sizeof(ids[0]), 0);
    for (long i = 1; i < n; ++i)
        if (ids[i - 1] >= ids[i])
            ordered = 0;
    check("current-eight-ordered", n >= 8 && ordered);
    for (unsigned i = 0; i < sizeof(names) / sizeof(names[0]); ++i) {
        char path[64];
        snprintf(path, sizeof(path), "/proc/self/ns/%s", names[i]);
        if (ns_id(path, &current_ids[i]) < 0 || !contains(ids, n, current_ids[i]))
            matched = 0;
    }
    int mount_fd = open("/proc/self/ns/mnt", O_RDONLY | O_CLOEXEC);
    if (mount_fd < 0 || ioctl(mount_fd, NS_GET_MNTNS_ID_WIRE, &one) < 0 || one != current_ids[7])
        matched = 0;
    if (mount_fd >= 0)
        close(mount_fd);
    check("nsfs-id-matches-list", matched);

    req.owner = UINT64_MAX;
    n = list(&req, ids, sizeof(ids) / sizeof(ids[0]), 0);
    check("current-owner-filter",
          n >= 7 && !contains(ids, n, current_ids[2]) && contains(ids, n, current_ids[7]));
    req.owner = 0;
    req.types = CLONE_NEWNS;
    req.after = current_ids[7] - 1;
    check("type-and-cursor", list(&req, &one, 1, 0) == 1 && one == current_ids[7]);
    req.after = UINT64_MAX;
    check("max-cursor-wrap", list(&req, &one, 1, 0) == 1 && one == current_ids[7]);
    req.after--;
    EXPECT_ERR("end-cursor-before-output", list(&req, (void *)1, 1, 0), ENOENT);
    req.after = 0;
    req.owner = 9; /* Linux leaves ID 9 unused between fixed and dynamic IDs. */
    EXPECT_ERR("unknown-owner", list(&req, ids, 1, 0), EINVAL);
    req.owner = 0;
    req.types = 0;

    EXPECT_ERR("flags-before-count", list((void *)1, (void *)-1, 1000001, 1), EINVAL);
    EXPECT_ERR("count-before-output", list((void *)1, (void *)-1, 1000001, 0), EOVERFLOW);
    req.size = 31;
    EXPECT_ERR("bad-range-before-request", list(&req, (void *)-1, 0, 0), EFAULT);
    EXPECT_ERR("size-min", list(&req, ids, 1, 0), EINVAL);
    req.size = 4097;
    EXPECT_ERR("size-max", list(&req, ids, 1, 0), E2BIG);
    req.size = sizeof(req);
    req.spare = 1;
    EXPECT_ERR("spare1", list(&req, ids, 1, 0), EINVAL);
    req.spare = 0;
    req.spare2 = 1;
    check("spare2", list(&req, ids, 1, 0) == 1);
    req.spare2 = 0;
    req.types = 1;
    EXPECT_ERR("unknown-mask", list(&req, ids, 1, 0), EOPNOTSUPP);
    req.types = 0;

    struct {
        struct listns_request req;
        uint64_t tail;
    } extension = { .req = req };
    extension.req.size = sizeof(extension);
    check("zero-tail", list(&extension, ids, 1, 0) == 1);
    extension.tail = 1;
    EXPECT_ERR("nonzero-tail", list(&extension, ids, 1, 0), E2BIG);

    long page = sysconf(_SC_PAGESIZE);
    if (page > 0) {
        char *mapping = mmap(NULL, (size_t)page * 2, PROT_READ | PROT_WRITE,
                             MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
        if (mapping != MAP_FAILED) {
            uint64_t *cross = (void *)(mapping + page - sizeof(*cross));
            *cross = UINT64_MAX;
            if (mprotect(mapping + page, (size_t)page, PROT_NONE) == 0) {
                EXPECT_ERR("partial-output-fault", list(&req, cross, 2, 0), EFAULT);
                check("partial-output-prefix", *cross == ids[0]);
                struct listns_request *extended = (void *)((char *)cross - sizeof(*extended));
                *extended = req;
                extended->size = 96;
                *cross = 1;
                EXPECT_ERR("nonzero-tail-before-fault", list(extended, &one, 1, 0), E2BIG);
                *cross = 0;
                EXPECT_ERR("zero-tail-then-fault", list(extended, &one, 1, 0), EFAULT);
            } else {
                check("partial-output-fault", 0);
            }
            munmap(mapping, (size_t)page * 2);
        } else {
            check("partial-output-fault", 0);
        }
    } else {
        check("partial-output-fault", 0);
    }
    check_fd_lifetime();
    if (failed)
        return 1;
    printf("THEKERNEL_ABI_RESULT %s pass\n", case_name);
    puts("THEKERNEL_LISTNS_DIFFERENTIAL_OK");
    return 0;
}
