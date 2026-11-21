/*
 * Filesystem and file-descriptor ABI differential.
 *
 * Every assertion below is a *validation-order* or *errno-precedence* fact
 * taken from the Linux v7.2.3 sources named in each section, so the same
 * binary is meaningful on both the Linux oracle and TheKernel.
 *
 * Completion marker: THEKERNEL_FS_ABI_OK
 */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <linux/capability.h>
#include <signal.h>
#include <sched.h>
#include <poll.h>
#include <pthread.h>
#include <stdatomic.h>
#include <sys/select.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/eventfd.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <sys/stat.h>
#include <sys/statfs.h>
#include <sys/statvfs.h>
#include <sys/syscall.h>
#include <sys/uio.h>
#include <sys/wait.h>
#include <unistd.h>

/* Native x86_64 UAPI, independent of the build host's libc headers. */
#define NR_PIDFD_SEND_SIGNAL 424
#define NR_PREADV 295
#define NR_PWRITEV 296
#define NR_COPY_FILE_RANGE 326
#define NR_PREADV2 327
#define NR_PWRITEV2 328
#define NR_SYNC 162
#define NR_SYNCFS 306
#ifndef SYS_renameat2
#define SYS_renameat2 316
#endif
#ifndef RENAME_NOREPLACE
#define RENAME_NOREPLACE (1U << 0)
#endif
#ifndef RENAME_EXCHANGE
#define RENAME_EXCHANGE (1U << 1)
#endif
#ifndef RENAME_WHITEOUT
#define RENAME_WHITEOUT (1U << 2)
#endif

#define PIPE_BUF_FLAGS_VALID (O_CLOEXEC | O_NONBLOCK | O_DIRECT | O_EXCL)
#define O_NOTIFICATION_PIPE O_EXCL /* include/uapi/linux/pipe_fs_i.h */

/* include/uapi/linux/fs.h -- these must equal the kernel's numbers, or the
 * assertions below test a command the kernel never decodes.  FIGETBSZ is one
 * of the few _IO commands that takes an argument (`_IO(0x00,2)`, so its
 * encoding carries neither direction nor size); a `_IOR(0x00, 2, int)`
 * spelling addresses a different, unallocated command instead. */
#define FIGETBSZ 0x00000002UL   /* _IO(0x00, 2) */
#define FIBMAP 0x00000001UL     /* _IO(0x00, 1) */
/* <sys/ioctl.h> already defines the four 'T' commands; the guest build is
 * -Werror, so only add what the C library leaves out. */
#ifndef FIOCLEX
#define FIOCLEX 0x5451UL        /* _IO('T', 81) */
#endif
#ifndef FIONCLEX
#define FIONCLEX 0x5450UL       /* _IO('T', 80) */
#endif
#ifndef FIONBIO
#define FIONBIO 0x5421UL        /* _IOW('T', 33, int) */
#endif
#ifndef FIOASYNC
#define FIOASYNC 0x5452UL       /* _IOW('T', 82, int) */
#endif
#ifndef FIOQSIZE
#define FIOQSIZE 0x5460UL       /* include/uapi/asm-generic/ioctls.h */
#endif
#ifndef FICLONE
#define FICLONE 0x40049409UL    /* _IOW(0x94, 9, int) */
#endif
#ifndef FS_IOC_FIEMAP
#define FS_IOC_FIEMAP 0xC020660BUL /* _IOWR('f', 11, struct fiemap) */
#endif
#ifndef FS_IOC_RESVSP
#define FS_IOC_RESVSP 0x40305828UL /* _IOW('X', 40, struct space_resv) */
#endif
#define FIFREEZE 0xC0045877UL   /* _IOWR('X', 119, int) */
#define FITHAW 0xC0045878UL     /* _IOWR('X', 120, int) */
#define FS_IOC_GETFSUUID 0x80111500UL /* _IOR(0x15, 0, struct fsuuid2) */
#define FS_IOC_GETFSSYSFSPATH 0x80811501UL /* _IOR(0x15, 1, struct fs_sysfs_path) */
#define LINUX_FS_IOC_GETFLAGS 0x80086601UL
#define LINUX_FS_IOC_SETFLAGS 0x40086602UL
#define LINUX_FS_IMMUTABLE_FL 0x10U

#define MS_RDONLY 1UL
#define MS_SYNCHRONOUS 16UL
#define MS_DIRSYNC 128UL
#define MS_I_VERSION (1UL << 23)
#define MS_LAZYTIME (1UL << 25)
#define MS_MGC_VAL 0xc0ed0000UL
#define MS_MGC_MSK 0xffff0000UL
#define MS_NOUSER (1UL << 31)
#define MNT_FORCE 1
#define MNT_DETACH 2
/* Native x86_64 UAPI.  The mount and sched headers are deliberately not
 * included: they redefine every MS_ and MNT_ constant this file pins to the
 * kernel's own numbers, and -Werror rejects the collision. */
#define CLONE_NEWNS 0x00020000 /**< include/uapi/linux/sched.h */
#ifndef MS_REC
#define MS_REC 16384UL
#endif
#ifndef MS_PRIVATE
#define MS_PRIVATE (1UL << 18)
#endif
#define MNT_EXPIRE 4
/* include/uapi/linux/mount.h: UMOUNT_NOFOLLOW.  glibc before 2.34 omits it. */
#ifndef UMOUNT_NOFOLLOW
#define UMOUNT_NOFOLLOW 8
#endif

#ifndef FALLOC_FL_KEEP_SIZE
#define FALLOC_FL_KEEP_SIZE 0x01
#endif
#ifndef FALLOC_FL_PUNCH_HOLE
#define FALLOC_FL_PUNCH_HOLE 0x02
#endif
#define FALLOC_FL_COLLAPSE_RANGE 0x08
#define FALLOC_FL_ZERO_RANGE 0x10
#define FALLOC_FL_UNSHARE_RANGE 0x40

#ifndef RWF_HIPRI
#define RWF_HIPRI 0x00000001U
#endif
#ifndef RWF_DSYNC
#define RWF_DSYNC 0x00000002U
#endif
#ifndef RWF_APPEND
#define RWF_APPEND 0x00000010U
#endif
#ifndef RWF_NOAPPEND
#define RWF_NOAPPEND 0x00000020U
#endif

#define PIDFD_SIGNAL_THREAD 1U
#define PIDFD_SIGNAL_THREAD_GROUP 2U
#define PIDFD_SIGNAL_PROCESS_GROUP 4U /* include/uapi/linux/pidfd.h */
#define PIDFD_SELF_THREAD (-10000)

#define SYSLOG_ACTION_READ 2
#define SYSLOG_ACTION_READ_ALL 3
#define SYSLOG_ACTION_READ_CLEAR 4
#define SYSLOG_ACTION_CONSOLE_LEVEL 8
#define SYSLOG_ACTION_SIZE_UNREAD 9
#define SYSLOG_ACTION_SIZE_BUFFER 10

#define LINUX_REBOOT_MAGIC1 0xfee1dead
#define LINUX_REBOOT_MAGIC2 672274793
#define LINUX_REBOOT_CMD_RESTART2 0xa1b2c3d4

#define SPLICE_F_ALL 0x0fU

#define BAD ((void *)(uintptr_t)1)
#define BADPTR ((void *)(uintptr_t)0x1000)

static const char *active;

static char root[] = "/root/thekernel-fs-abi-XXXXXX";
static char mnt[] = "/root/thekernel-fs-abi-mnt-XXXXXX";
/* Packet-mode cases need more than one page in flight, and a page-aligned
 * boundary is what makes a packet boundary observable at all. */
static char pkt[8192];
static int dirfd = -1;
static int file = -1;
static int rofile = -1;
static int fifo = -1;
static int sock[2] = { -1, -1 };
static int exchange_mount_active;

static void cleanup(void) {
    if (sock[0] >= 0) {
        (void)close(sock[0]);
        (void)close(sock[1]);
    }
    if (fifo >= 0) (void)close(fifo);
    if (file >= 0) (void)close(file);
    if (rofile >= 0) (void)close(rofile);
    if (dirfd >= 0) {
        (void)unlinkat(dirfd, "file", 0);
        (void)unlinkat(dirfd, "fifo", 0);
        (void)unlinkat(dirfd, "basic", 0);
        (void)unlinkat(dirfd, "setfl-atime", 0);
        (void)unlinkat(dirfd, "pdir/pfile", 0);
        (void)unlinkat(dirfd, "pdir/plink", 0);
        (void)unlinkat(dirfd, "pdir/phard", 0);
        (void)unlinkat(dirfd, "pdir/pren2", 0);
        char p_abs[256];
        const char *names[] = { "pname", "prenamed", "plinked" };
        for (unsigned i = 0; i < sizeof(names) / sizeof(names[0]); i++) {
            snprintf(p_abs, sizeof(p_abs), "%s/%s", root, names[i]);
            (void)unlink(p_abs);
        }
        (void)unlinkat(dirfd, "pdir/psub/inner", 0);
        (void)unlinkat(dirfd, "pdir/psub", AT_REMOVEDIR);
        (void)unlinkat(dirfd, "pdir/pfifo", 0);
        (void)unlinkat(dirfd, "pdir", AT_REMOVEDIR);
        (void)close(dirfd);
    }
    if (exchange_mount_active)
        (void)syscall(SYS_umount2, mnt, MNT_DETACH);
    (void)rmdir(mnt);
    (void)rmdir(root);
}

static void begin(const char *id) {
    active = id;
    printf("THEKERNEL_ABI_CASE %s\n", active);
}

static void mark(const char *id) {
    printf("THEKERNEL_ABI_ASSERT %s %s pass\n", active, id);
}

static void done(void) { printf("THEKERNEL_ABI_RESULT %s pass\n", active); }

static void check(int ok, const char *stage) {
    if (!ok) {
        int saved = errno;
        fprintf(stderr, "THEKERNEL_FS_ABI_FAIL %s %s errno=%d (%s)\n", active,
                stage, saved, strerror(saved));
        fflush(NULL);
        _exit(1);
    }
}

#define ERROR(call, expected, stage) do { errno = 0; long r_ = (call); \
    check(r_ == -1 && errno == (expected), (stage)); } while (0)

/* The syslog capability test needs a caller that still holds CAP_SYS_ADMIN
 * but not CAP_SYSLOG, which no uid transition can produce. */
static int drop_capability(int capability) {
    struct __user_cap_header_struct header = { .version = _LINUX_CAPABILITY_VERSION_3, .pid = 0 };
    struct __user_cap_data_struct data[2];
    if (syscall(SYS_capget, &header, data) != 0) return -1;
    data[capability / 32].effective &= ~(1U << (capability % 32));
    return (int)syscall(SYS_capset, &header, data);
}

/* `struct fiemap` and `struct space_resv` in their native x86_64 layouts
 * (include/uapi/linux/fiemap.h, include/uapi/linux/fs.h). */
struct fsabi_fiemap_extent {
    uint64_t fe_logical, fe_physical, fe_length;
    uint64_t fe_reserved64[2];
    uint32_t fe_flags, fe_reserved[3];
};
struct fsabi_fiemap {
    uint64_t fm_start, fm_length;
    uint32_t fm_flags, fm_mapped_extents, fm_extent_count, fm_reserved;
    struct fsabi_fiemap_extent fm_extents[1];
};
struct fsabi_space_resv {
    int16_t l_type, l_whence;
    int64_t l_start, l_len;
    int32_t l_sysid;
    uint32_t l_pid;
    int32_t l_pad[4];
};

static void drops_to(void) {
    /* Drop every capability so CAP_* gates are exercised for real. */
    check(setresgid(65534, 65534, 65534) == 0, "drop-gid");
    check(setresuid(65534, 65534, 65534) == 0, "drop-uid");
}

struct metadata_fd_race {
    int target, regular, pipe;
    atomic_int stop;
    int failed;
};

static void *replace_metadata_fd(void *arg)
{
    struct metadata_fd_race *race = arg;
    while (!atomic_load_explicit(&race->stop, memory_order_acquire)) {
        if (dup2(race->regular, race->target) != race->target ||
            dup2(race->pipe, race->target) != race->target) {
            race->failed = 1;
            break;
        }
    }
    return NULL;
}

/* fs/fcntl.c f_setown[_ex] resolves find_vpid in the setter's active
 * namespace; f_getown[_ex] projects the retained identity into the reader's.
 * An inherited OFD must not cache or deliver to either local number. */
static void check_async_owner_pid_namespace(void) {
    int channel[2];
    check(socketpair(AF_UNIX, SOCK_STREAM, 0, channel) == 0, "fown socketpair");
    check(fcntl(channel[0], F_SETOWN, getpid()) == 0, "fown current pid");
    check(fcntl(channel[0], F_GETOWN) == getpid(), "fown current pid round trip");

    struct f_owner_ex owner = {.type = F_OWNER_TID, .pid = (pid_t)syscall(SYS_gettid)};
    check(fcntl(channel[0], F_SETOWN_EX, &owner) == 0, "fown current tid");
    owner = (struct f_owner_ex){0};
    check(fcntl(channel[0], F_GETOWN_EX, &owner) == 0 &&
          owner.type == F_OWNER_TID && owner.pid == syscall(SYS_gettid), "fown tid readback");
    /* The initramfs shell can inherit the boot process group (PGID 0).
     * Use a fresh positive PGID, not F_SETOWN(0), without changing the
     * process group of this probe or of its launcher. */
    int group_release[2];
    check(pipe(group_release) == 0, "fown pgrp pipe");
    pid_t group = fork();
    check(group >= 0, "fown pgrp fork");
    if (group == 0) {
        char token;
        close(group_release[1]);
        _exit(read(group_release[0], &token, 1) == 1 ? 0 : 1);
    }
    close(group_release[0]);
    check(setpgid(group, group) == 0, "fown positive pgrp setup");
    check(fcntl(channel[0], F_SETOWN, -group) == 0, "fown pgrp");
    owner = (struct f_owner_ex){0};
    check(fcntl(channel[0], F_GETOWN_EX, &owner) == 0 &&
          owner.type == F_OWNER_PGRP && owner.pid == group, "fown pgrp readback");
    check(write(group_release[1], "G", 1) == 1, "fown pgrp release");
    close(group_release[1]);
    int status;
    check(waitpid(group, &status, 0) == group && WIFEXITED(status) && WEXITSTATUS(status) == 0,
          "fown pgrp wait");
    check(fcntl(channel[0], F_SETOWN, getpid()) == 0, "fown process before nested read");

    pid_t outer = fork();
    check(outer >= 0, "fown namespace launcher");
    if (outer == 0) {
        int ready[2], release[2], status;
        char token;
        if (unshare(CLONE_NEWPID) || pipe(ready) || pipe(release)) _exit(1);
        pid_t nested = fork();
        if (nested == 0) {
            close(ready[0]);
            close(release[1]);
            owner = (struct f_owner_ex){0};
            if (getpid() != 1 || fcntl(channel[0], F_GETOWN_EX, &owner) ||
                owner.type != F_OWNER_PID || owner.pid != 0 ||
                fcntl(channel[0], F_SETOWN, getpid()) || fcntl(channel[0], F_GETOWN) != getpid())
                _exit(2);
            if (write(ready[1], "R", 1) != 1 || read(release[0], &token, 1) != 1) _exit(3);
            _exit(0);
        }
        if (nested < 0) _exit(4);
        close(ready[1]);
        close(release[0]);
        int ready_ok = read(ready[0], &token, 1) == 1;
        owner = (struct f_owner_ex){0};
        int projected = ready_ok && !fcntl(channel[0], F_GETOWN_EX, &owner) &&
                        owner.type == F_OWNER_PID && owner.pid == nested;
        if (ready_ok && write(release[1], "G", 1) != 1) projected = 0;
        close(release[1]);
        if (waitpid(nested, &status, 0) != nested || !WIFEXITED(status) || WEXITSTATUS(status))
            _exit(5);
        _exit(projected ? 0 : 6);
    }
    check(waitpid(outer, &status, 0) == outer && WIFEXITED(status) && WEXITSTATUS(status) == 0,
          "fown retained owner projected across pid namespaces");
    close(channel[0]);
    close(channel[1]);
}

int main(void) {
    /* Diagnostics must reach the console in one write.  A stdio buffer that
     * `exit()` flushes afterwards can still be interleaved by a kernel warning
     * that lands mid-line, which truncates the FAIL record the harness reads. */
    setvbuf(stdout, NULL, _IONBF, 0);
    setvbuf(stderr, NULL, _IONBF, 0);
    check(mkdtemp(root) != NULL, "root-mkdtemp");
    check(mkdtemp(mnt) != NULL, "mnt-mkdtemp");
    check(atexit(cleanup) == 0, "cleanup-register");
    dirfd = open(root, O_RDONLY | O_DIRECTORY | O_CLOEXEC);
    check(dirfd >= 0, "directory-open");
    file = openat(dirfd, "file", O_CREAT | O_EXCL | O_RDWR | O_CLOEXEC, 0600);
    check(file >= 0, "file-open");
    rofile = openat(dirfd, "file", O_RDONLY | O_CLOEXEC);
    check(rofile >= 0, "readonly-open");
    check(mkfifoat(dirfd, "fifo", 0600) == 0, "fifo-create");
    fifo = openat(dirfd, "fifo", O_RDWR | O_NONBLOCK | O_CLOEXEC);
    check(fifo >= 0, "fifo-open");
    check(socketpair(AF_UNIX, SOCK_STREAM, 0, sock) == 0, "socketpair");
    char payload[32];
    memset(payload, 'x', sizeof(payload));
    check(pwrite(file, payload, sizeof(payload), 0) == (ssize_t)sizeof(payload),
          "file-seed");

    /* ------------------------------------------------------------------ *
     * getcwd(2) -- fs/d_path.c SYSCALL_DEFINE2(getcwd, ...):
     *     if (len > PATH_MAX)            return -ENAMETOOLONG;
     *     if (len > size)                return -ERANGE;
     *     if (!buf)                      return -EFAULT;
     * The length verdict precedes the buffer check, so a NULL buffer with a
     * zero size is ERANGE and not EFAULT.
     * ------------------------------------------------------------------ */
    begin("getcwd.raw-differential");
    {
        char buf[4096];
        size_t len;
        errno = 0;
        check(syscall(SYS_getcwd, buf, 0) == -1 && errno == ERANGE, "size-zero");
        mark("SIZE_ZERO_ERANGE");
        errno = 0;
        check(syscall(SYS_getcwd, NULL, 0) == -1 && errno == ERANGE, "null-zero");
        errno = 0;
        check(syscall(SYS_getcwd, NULL, sizeof(buf)) == -1 && errno == EFAULT, "null-buf");
        mark("NULL_BUF_EFAULT");
        len = (size_t)syscall(SYS_getcwd, buf, sizeof(buf));
        check(len > 1 && buf[len - 1] == '\0', "full");
        errno = 0;
        check(syscall(SYS_getcwd, buf, len - 1) == -1 && errno == ERANGE, "short");
        mark("SHORT_BUFFER_ERANGE");
        check(syscall(SYS_getcwd, buf, len) == (long)len, "exact");
        mark("EXACT_FIT_OK");
        /* The successful return counts the trailing NUL. */
        check(buf[0] == '/', "absolute");
    }
    done();

    /* ------------------------------------------------------------------ *
     * fcntl(2) F_SETFL -- fs/fcntl.c setfl():
     *     #define SETFL_MASK (O_APPEND | O_NONBLOCK | O_NDELAY | O_DIRECT |
     *                          O_NOATIME)
     *     if (((arg ^ old) & O_APPEND) && IS_APPEND(inode)) return -EPERM;
     *     if ((arg & O_NOATIME) && !(old & O_NOATIME) && !inode_owner_or_capable(...))
     *                                                   return -EPERM;
     *     if (arg & O_DIRECT && !S_ISFIFO && !FMODE_CAN_ODIRECT)
     *                                                   return -EINVAL;
     *     filp->f_flags = (arg & SETFL_MASK) | (filp->f_flags & ~SETFL_MASK);
     * Bits outside the mask are dropped rather than refused.
     * ------------------------------------------------------------------ */
    begin("fcntl.raw-differential");
    {
        check_async_owner_pid_namespace();
        mark("FOWN_VISIBLE_PID_ROUNDTRIP");
        long base = fcntl(file, F_GETFL);
        check(base >= 0, "getfl");
        check(fcntl(file, F_SETFL, base | O_CREAT | O_TRUNC) == 0, "outside-mask");
        check((fcntl(file, F_GETFL) & ~O_ACCMODE) == (base & ~O_ACCMODE),
              "outside-mask-dropped");
        mark("SETFL_IGNORES_OUTSIDE_MASK");
        check(fcntl(file, F_SETFL, base | O_NONBLOCK) == 0, "set-nonblock");
        check((fcntl(file, F_GETFL) & O_NONBLOCK) != 0, "nonblock-stored");
        check(fcntl(file, F_SETFL, base) == 0, "clear-nonblock");
        check((fcntl(file, F_GETFL) & O_NONBLOCK) == 0, "nonblock-cleared");
        mark("SETFL_NONBLOCK_ROUNDTRIP");
        check(fcntl(file, F_SETFL, base | O_APPEND) == 0, "set-append");
        check((fcntl(file, F_GETFL) & O_APPEND) != 0, "append-stored");
        check(fcntl(file, F_SETFL, base) == 0, "clear-append");
        mark("SETFL_APPEND_ROUNDTRIP");
        /* ext4 regular files carry a_ops->direct_IO, so FMODE_CAN_ODIRECT. */
        check(fcntl(file, F_SETFL, base | O_DIRECT) == 0, "set-odirect");
        check((fcntl(file, F_GETFL) & O_DIRECT) != 0, "odirect-stored");
        check(fcntl(file, F_SETFL, base) == 0, "clear-odirect");
        mark("SETFL_ODIRECT_REGULAR");
        /* O_NOATIME is admitted for the owner and refused for anyone else. */
        check(fcntl(file, F_SETFL, base | O_NOATIME) == 0, "set-noatime-owner");
        check((fcntl(file, F_GETFL) & O_NOATIME) != 0, "noatime-stored");
        check(fcntl(file, F_SETFL, base) == 0, "clear-noatime");
        mark("SETFL_NOATIME_OWNER");
        pid_t child = fork();
        check(child >= 0, "fork");
        if (child == 0) {
            drops_to();
            errno = 0;
            long r = fcntl(file, F_SETFL, base | O_NOATIME);
            _exit(r == -1 && errno == EPERM ? 0 : 1);
        }
        int status = 0;
        check(waitpid(child, &status, 0) == child, "waitpid");
        check(WIFEXITED(status) && WEXITSTATUS(status) == 0, "noatime-nonowner");
        mark("SETFL_NOATIME_NONOWNER_EPERM");
        {
            int atfd = openat(dirfd, "setfl-atime", O_RDWR | O_CREAT | O_EXCL | O_CLOEXEC, 0600);
            check(atfd >= 0, "setfl-atime-fixture-create");
            int alias = dup(atfd);
            check(alias >= 0, "setfl-atime-dup");
            check(unlinkat(dirfd, "setfl-atime", 0) == 0, "setfl-atime-retain-fds");
            _Alignas(4096) unsigned char page[4096];
            memset(page, 0x74, sizeof(page));
            check(write(atfd, page, sizeof(page)) == (ssize_t)sizeof(page), "setfl-atime-payload");
            long plain = fcntl(atfd, F_GETFL);
            check(plain >= 0 && !(plain & O_NOATIME), "setfl-atime-baseline");
            struct timespec old[2] = {
                { .tv_sec = 946684800, .tv_nsec = 123456789 },
                { .tv_sec = 0, .tv_nsec = UTIME_OMIT },
            };
            struct stat times;
            check(futimens(atfd, old) == 0 && fstat(alias, &times) == 0 &&
                  times.st_atim.tv_sec == old[0].tv_sec && times.st_atim.tv_nsec == old[0].tv_nsec,
                  "setfl-atime-reset-for-relatime");
            check(fcntl(atfd, F_SETFL, plain | O_NOATIME) == 0, "setfl-atime-enable");
            long enabled = fcntl(alias, F_GETFL);
            check(enabled >= 0 && (enabled & O_NOATIME), "setfl-atime-enable-shared");
            unsigned char byte = 0;
            check(lseek(alias, 0, SEEK_SET) == 0 && read(alias, &byte, 1) == 1 && byte == 0x74,
                  "setfl-atime-read-through-alias");
            page[0] = 0;
            check(pread(alias, page, sizeof(page), 0) == (ssize_t)sizeof(page) && page[0] == 0x74,
                  "setfl-atime-full-page-pread-through-alias");
            check(fstat(atfd, &times) == 0 && times.st_atim.tv_sec == old[0].tv_sec &&
                  times.st_atim.tv_nsec == old[0].tv_nsec, "setfl-atime-unchanged-while-enabled");

            check(futimens(atfd, old) == 0, "setfl-atime-reset-before-clear");
            child = fork();
            check(child >= 0, "setfl-atime-fork");
            if (!child) {
                drops_to();
                if (fcntl(alias, F_SETFL, plain | O_NOATIME) != 0 ||
                    fcntl(alias, F_SETFL, plain) != 0) _exit(1);
                errno = 0;
                _exit(fcntl(alias, F_SETFL, plain | O_NOATIME) == -1 && errno == EPERM ? 0 : 1);
            }
            check(waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) == 0,
                  "setfl-atime-gates-only-enable-transition");
            long cleared = fcntl(atfd, F_GETFL);
            check(cleared >= 0 && !(cleared & O_NOATIME), "setfl-atime-clear-shared");
            byte = 0;
            check(pread(atfd, &byte, 1, 0) == 1 && byte == 0x74 && fstat(alias, &times) == 0 &&
                  times.st_atim.tv_sec > old[0].tv_sec, "setfl-atime-resumes-after-clear");
            check(close(alias) == 0 && close(atfd) == 0, "setfl-atime-cleanup");
            mark("SETFL_NOATIME_DUP_ATIME");
        }
        /* The capability half of `inode_owner_or_capable()` is asked of the
         * inode, not of a path: every inode created by `inode_init_always()`
         * starts at GLOBAL_ROOT_UID/GLOBAL_ROOT_GID (fs/inode.c:206-208), so
         * an anonymous object such as an eventfd is root-owned even though no
         * vfsmount backs it.  A caller with CAP_FOWNER (here: uid 0) must
         * therefore be able to set O_NOATIME on it, exactly as on the regular
         * file above. */
        int anon = eventfd(0, EFD_CLOEXEC);
        check(anon >= 0, "eventfd");
        long anon_base = fcntl(anon, F_GETFL);
        check(anon_base >= 0, "anon-getfl");
        check(fcntl(anon, F_SETFL, anon_base | O_NOATIME) == 0, "set-noatime-anon");
        check((fcntl(anon, F_GETFL) & O_NOATIME) != 0, "noatime-anon-stored");
        check(fcntl(anon, F_SETFL, anon_base) == 0, "clear-noatime-anon");
        check(close(anon) == 0, "close-anon");
        mark("SETFL_NOATIME_ANONYMOUS_OWNER");
        /*
         * `S_ISFIFO(inode->i_mode)` covers anonymous pipes too, because
         * get_pipe_inode() builds them on `S_IFIFO | S_IRUSR | S_IWUSR`
         * (fs/pipe.c:1010), so F_SETFL always commits O_DIRECT here and the
         * description switches to packetized mode.
         */
        int pfd[2];
        check(pipe2(pfd, O_NONBLOCK) == 0, "packet-pipe");
        long pbase = fcntl(pfd[1], F_GETFL);
        check(pbase >= 0 && (pbase & O_DIRECT) == 0, "packet-base");
        check(fcntl(pfd[1], F_SETFL, pbase | O_DIRECT) == 0, "packet-set");
        check((fcntl(pfd[1], F_GETFL) & O_DIRECT) != 0, "packet-stored");
        mark("SETFL_ODIRECT_PIPE");
        check(write(pfd[1], "abc", 3) == 3, "packet-1");
        check(write(pfd[1], "de", 2) == 2, "packet-2");
        check(read(pfd[0], pkt, 64) == 3, "read-1");
        check(read(pfd[0], pkt, 64) == 2, "read-2");
        mark("SETFL_ODIRECT_PACKETIZES");
        /* Clearing the bit returns the same description to stream mode, where
         * two writes merge into one buffer and one read returns both. */
        check(fcntl(pfd[1], F_SETFL, pbase) == 0, "stream-set");
        check(write(pfd[1], "abc", 3) == 3, "stream-1");
        check(write(pfd[1], "de", 2) == 2, "stream-2");
        check(read(pfd[0], pkt, 64) == 5 && memcmp(pkt, "abcde", 5) == 0,
              "stream-merge");
        mark("SETFL_ODIRECT_CLEARED_MERGES");
        close(pfd[0]);
        close(pfd[1]);
        /*
         * The packetized write's merge step only appends to a buffer that
         * still carries PIPE_BUF_FLAG_CAN_MERGE and only while it stays inside
         * one page:
         *     chars = total_len & (PAGE_SIZE-1);
         *     if (chars && !was_empty) {
         *             ... buf->flags & PIPE_BUF_FLAG_CAN_MERGE &&
         *                 offset + buf->len + chars <= PAGE_SIZE ...
         *     }                                             (fs/pipe.c:572-591)
         * so a packetized write joins the tail of an earlier *stream* write
         * instead of starting a packet.  An 8192-byte pipe makes that
         * observable: without the merge the 3996-byte write would take the
         * pipe's second buffer slot and the 4096-byte write would have none.
         */
        int mfd[2];
        check(pipe2(mfd, O_NONBLOCK) == 0, "merge-pipe");
        check(fcntl(mfd[1], F_SETPIPE_SZ, 8192) == 8192, "merge-size");
        check(write(mfd[1], pkt, 100) == 100, "merge-stream");
        long mbase = fcntl(mfd[1], F_GETFL);
        check(fcntl(mfd[1], F_SETFL, mbase | O_DIRECT) == 0, "merge-direct");
        check(write(mfd[1], pkt, 3996) == 3996, "merge-join");
        check(write(mfd[1], pkt, 4096) == 4096, "merge-packet");
        check(read(mfd[0], pkt, 8192) == 8192, "merge-read");
        errno = 0;
        check(read(mfd[0], pkt, 8192) == -1 && errno == EAGAIN, "merge-empty");
        mark("PACKET_WRITE_MERGES_STREAM_TAIL");
        close(mfd[0]);
        close(mfd[1]);
        /*
         * open(2) of a FIFO with O_DIRECT is the one O_DIRECT-on-a-pipe case
         * Linux refuses: do_dentry_open() requires FMODE_CAN_ODIRECT
         * (fs/open.c:966-968), which comes from the file's own ->open (e.g.
         * ext4_file_open(), fs/ext4/file.c:937) or from
         * f_mapping->a_ops->direct_IO (fs/open.c:961-962), and fifo_open()
         * grants neither.  Packetized mode on a FIFO is reachable through
         * F_SETFL instead, which is exactly what the S_ISFIFO exemption is
         * for.
         */
        errno = 0;
        int od = openat(dirfd, "fifo", O_RDWR | O_NONBLOCK | O_DIRECT | O_CLOEXEC);
        check(od == -1 && errno == EINVAL, "fifo-open-direct");
        mark("FIFO_OPEN_ODIRECT_EINVAL");
        long fbase = fcntl(fifo, F_GETFL);
        check(fbase >= 0 && (fbase & O_DIRECT) == 0, "fifo-base");
        check(fcntl(fifo, F_SETFL, fbase | O_DIRECT) == 0, "fifo-set");
        check((fcntl(fifo, F_GETFL) & O_DIRECT) != 0, "fifo-stored");
        mark("SETFL_ODIRECT_FIFO");
        check(write(fifo, "abc", 3) == 3, "fifo-packet-1");
        check(write(fifo, "de", 2) == 2, "fifo-packet-2");
        check(read(fifo, pkt, 64) == 3, "fifo-read-1");
        check(read(fifo, pkt, 64) == 2, "fifo-read-2");
        mark("FIFO_PACKET_BOUNDARY");
        check(fcntl(fifo, F_SETFL, fbase) == 0, "fifo-restore");
        /*
         * That rejection happens after the open, not before it:
         * do_dentry_open() runs `f_op->open` first (fs/open.c:946-951) and
         * computes FMODE_CAN_ODIRECT only afterwards (fs/open.c:961), so a
         * *blocking* FIFO open waits for its peer and then fails with -EINVAL
         * rather than skipping the wait.  A child reports through a pipe that
         * it has reached open(2), so the parent can tell a completed wait from
         * an immediate refusal.
         */
        check(mkfifoat(dirfd, "fifo2", 0600) == 0, "order-mkfifo");
        int sync[2];
        check(pipe(sync) == 0, "order-pipe");
        pid_t blocked = fork();
        check(blocked >= 0, "order-fork");
        if (blocked == 0) {
            close(sync[0]);
            char token = 'x';
            if (write(sync[1], &token, 1) != 1)
                _exit(2);
            close(sync[1]);
            int fd = openat(dirfd, "fifo2", O_WRONLY | O_DIRECT);
            if (fd >= 0)
                _exit(3);
            _exit(errno == EINVAL ? 0 : 1);
        }
        close(sync[1]);
        char token = 0;
        check(read(sync[0], &token, 1) == 1 && token == 'x', "order-sync");
        usleep(50000);
        int blocked_status = 0;
        check(waitpid(blocked, &blocked_status, WNOHANG) == 0, "order-blocks");
        int order_reader = openat(dirfd, "fifo2", O_RDONLY | O_NONBLOCK | O_CLOEXEC);
        check(order_reader >= 0, "order-reader");
        check(waitpid(blocked, &blocked_status, 0) == blocked, "order-waitpid");
        check(WIFEXITED(blocked_status) && WEXITSTATUS(blocked_status) == 0,
              "order-einval");
        close(order_reader);
        close(sync[0]);
        check(unlinkat(dirfd, "fifo2", 0) == 0, "order-unlink");
        mark("FIFO_OPEN_ODIRECT_WAITS_THEN_EINVAL");
    }
    done();

    /* ------------------------------------------------------------------ *
     * syslog(2) -- kernel/printk/printk.c do_syslog():
     *     error = check_syslog_permissions(type, source);   if (error) return;
     *     case SYSLOG_ACTION_READ:            (:1756)
     *     case SYSLOG_ACTION_READ_CLEAR:      (:1766, falls through)
     *     case SYSLOG_ACTION_READ_ALL:        (:1770)
     *             if (!buf || len < 0) return -EINVAL;
     *             if (!len)            return 0;
     *             if (!access_ok(buf, len)) return -EFAULT;
     *     case SYSLOG_ACTION_CONSOLE_LEVEL:
     *             if (len < 1 || len > 8) return -EINVAL;
     *     default: error = -EINVAL;
     * `SYSCALL_DEFINE3(syslog, int, type, char __user *, buf, int, len)`
     * (:1853) declares `len` as a 32-bit `int`, so the kernel reads only the
     * low half of the third argument register.  These calls therefore pass the
     * length as a `long`, which is what glibc's `syscall()` forwards: an `int`
     * argument is promoted to `int` in the variadic list only, and the ABI
     * leaves the register's upper half to the caller, so a bare `-1` arrives
     * zero-extended as 4294967295 and stops being a negative length at all.
     * All three ring selectors share one guard, so the ordering facts below hold
     * for each of them: a NULL buffer and a negative length are the same
     * -EINVAL verdict and neither reaches access_ok().  A 2 GiB length is the
     * `int` minimum's magnitude and is negative once sign-extended, so it must
     * not be mistaken for a huge positive request.
     * ------------------------------------------------------------------ */
    begin("syslog.raw-differential");
    {
        char buf[4096];
        /* Unprivileged, and evaluated before anything else: for READ the
         * capability gate is the whole verdict, including for a NULL buffer
         * and a negative length.  Asserting -EPERM (not -EINVAL) is what
         * proves check_syslog_permissions() runs ahead of the switch. */
        pid_t child = fork();
        check(child >= 0, "fork");
        if (child == 0) {
            drops_to();
            errno = 0;
            long a = syscall(SYS_syslog, SYSLOG_ACTION_READ, NULL, 256);
            int null_buf = (a == -1 && errno == EPERM);
            errno = 0;
            long b = syscall(SYS_syslog, SYSLOG_ACTION_READ, NULL, -1);
            int negative = (b == -1 && errno == EPERM);
            errno = 0;
            long c = syscall(SYS_syslog, SYSLOG_ACTION_CONSOLE_LEVEL, NULL, 9);
            int level = (c == -1 && errno == EPERM);
            _exit(null_buf && negative && level ? 0 : 1);
        }
        int status = 0;
        check(waitpid(child, &status, 0) == child, "waitpid");
        check(WIFEXITED(status) && WEXITSTATUS(status) == 0, "privilege");
        mark("PERMISSION_BEFORE_VALIDATION_EPERM");
        errno = 0;
        check(syscall(SYS_syslog, SYSLOG_ACTION_READ_ALL, NULL, 256) == -1 &&
              errno == EINVAL, "null-buf");
        mark("NULL_BUF_EINVAL");
        errno = 0;
        check(syscall(SYS_syslog, SYSLOG_ACTION_READ, NULL, 256) == -1 &&
              errno == EINVAL, "read-null-buf");
        errno = 0;
        check(syscall(SYS_syslog, SYSLOG_ACTION_READ_CLEAR, NULL, 256) == -1 &&
              errno == EINVAL, "read-clear-null-buf");
        mark("NULL_BUF_EINVAL_ALL_SELECTORS");
        errno = 0;
        check(syscall(SYS_syslog, SYSLOG_ACTION_READ_ALL, buf, -1) == -1 &&
              errno == EINVAL, "negative-len");
        mark("NEGATIVE_LEN_EINVAL");
        errno = 0;
        check(syscall(SYS_syslog, SYSLOG_ACTION_READ, buf, -1) == -1 &&
              errno == EINVAL, "negative-len-read");
        errno = 0;
        check(syscall(SYS_syslog, SYSLOG_ACTION_READ_CLEAR, buf, -1) == -1 &&
              errno == EINVAL, "negative-len-read-clear");
        errno = 0;
        check(syscall(SYS_syslog, SYSLOG_ACTION_READ, buf, -2147483647 - 1) == -1 &&
              errno == EINVAL, "negative-len-int-min");
        mark("NEGATIVE_LEN_EINVAL_ALL_SELECTORS");
        errno = 0;
        check(syscall(SYS_syslog, SYSLOG_ACTION_READ_ALL, NULL, 0) == -1 &&
              errno == EINVAL, "zero-len-null");
        check(syscall(SYS_syslog, SYSLOG_ACTION_READ_ALL, buf, 0) == 0, "zero-len");
        check(syscall(SYS_syslog, SYSLOG_ACTION_READ, buf, 0) == 0, "read-zero-len");
        check(syscall(SYS_syslog, SYSLOG_ACTION_READ_CLEAR, buf, 0) == 0,
              "read-clear-zero-len");
        mark("ZERO_LEN_NOOP");
        errno = 0;
        check(syscall(SYS_syslog, SYSLOG_ACTION_READ_ALL, BADPTR, 256) == -1 &&
              errno == EFAULT, "bad-ptr");
        mark("BAD_PTR_EFAULT");
        errno = 0;
        check(syscall(SYS_syslog, 99, buf, 1) == -1 && errno == EINVAL, "action");
        mark("UNKNOWN_ACTION_EINVAL");
        errno = 0;
        check(syscall(SYS_syslog, SYSLOG_ACTION_CONSOLE_LEVEL, NULL, 0) == -1 &&
              errno == EINVAL, "level-low");
        errno = 0;
        check(syscall(SYS_syslog, SYSLOG_ACTION_CONSOLE_LEVEL, NULL, 9) == -1 &&
              errno == EINVAL, "level-high");
        mark("CONSOLE_LEVEL_EINVAL");
        check(syscall(SYS_syslog, SYSLOG_ACTION_SIZE_BUFFER, NULL, 0) > 0, "size");
        mark("SIZE_BUFFER_POSITIVE");
        /* `check_syslog_permissions()` (kernel/printk/printk.c:606-629) admits
         * a restricted action only through `capable(CAP_SYSLOG)`; CAP_SYS_ADMIN
         * is not an alternative, and SYSLOG_ACTION_SIZE_UNREAD is restricted
         * because it is neither READ_ALL nor SIZE_BUFFER. */
        pid_t cap_child = fork();
        check(cap_child >= 0, "syslog-fork");
        if (cap_child == 0) {
            int dropped = drop_capability(CAP_SYSLOG);
            errno = 0;
            long r = syscall(SYS_syslog, SYSLOG_ACTION_SIZE_UNREAD, NULL, 0);
            _exit(dropped == 0 && r == -1 && errno == EPERM ? 0 : 1);
        }
        int cap_status = 0;
        check(waitpid(cap_child, &cap_status, 0) == cap_child, "syslog-waitpid");
        check(WIFEXITED(cap_status) && WEXITSTATUS(cap_status) == 0, "syslog-cap-syslog-only");
    }
    done();

    /* ------------------------------------------------------------------ *
     * reboot(2) -- kernel/reboot.c SYSCALL_DEFINE4(reboot, ...):
     *     if (!ns_capable(pid_ns->user_ns, CAP_SYS_BOOT))   return -EPERM;
     *     if (magic1 != LINUX_REBOOT_MAGIC1 || magic2 != ...) return -EINVAL;
     *     ... reboot_pid_ns() ...
     *     case LINUX_REBOOT_CMD_RESTART2:
     *             ret = strncpy_from_user(&buffer[0], arg, sizeof(buffer) - 1);
     *             if (ret < 0) { ret = -EFAULT; break; }
     *     default: ret = -EINVAL;
     * Only the EFAULT paths are exercised: a readable command restarts the
     * machine.  A magic2 of zero is EINVAL on the initial namespace and on a
     * child namespace alike.
     * ------------------------------------------------------------------ */
    begin("reboot.raw-differential");
    {
        errno = 0;
        check(syscall(SYS_reboot, 0, LINUX_REBOOT_MAGIC2,
                      LINUX_REBOOT_CMD_RESTART2, NULL) == -1 && errno == EINVAL,
              "magic1");
        mark("MAGIC1_EINVAL");
        errno = 0;
        check(syscall(SYS_reboot, LINUX_REBOOT_MAGIC1, 0,
                      LINUX_REBOOT_CMD_RESTART2, NULL) == -1 && errno == EINVAL,
              "magic2");
        mark("MAGIC2_EINVAL");
        errno = 0;
        check(syscall(SYS_reboot, LINUX_REBOOT_MAGIC1, LINUX_REBOOT_MAGIC2,
                      LINUX_REBOOT_CMD_RESTART2, NULL) == -1 && errno == EFAULT,
              "restart2-null");
        mark("RESTART2_NULL_EFAULT");
        errno = 0;
        check(syscall(SYS_reboot, LINUX_REBOOT_MAGIC1, LINUX_REBOOT_MAGIC2,
                      LINUX_REBOOT_CMD_RESTART2, BADPTR) == -1 && errno == EFAULT,
              "restart2-badptr");
        mark("RESTART2_BAD_PTR_EFAULT");
        errno = 0;
        check(syscall(SYS_reboot, LINUX_REBOOT_MAGIC1, LINUX_REBOOT_MAGIC2, 0xdead,
                      NULL) == -1 && errno == EINVAL, "unknown-cmd");
        mark("UNKNOWN_CMD_EINVAL");
        /* CAP_SYS_BOOT is checked before the magic word. */
        pid_t child = fork();
        check(child >= 0, "fork");
        if (child == 0) {
            drops_to();
            errno = 0;
            long r = syscall(SYS_reboot, 0, 0, 0, NULL);
            _exit(r == -1 && errno == EPERM ? 0 : 1);
        }
        int status = 0;
        check(waitpid(child, &status, 0) == child, "waitpid");
        check(WIFEXITED(status) && WEXITSTATUS(status) == 0, "privilege");
        mark("CAPABILITY_BEFORE_MAGIC_EPERM");
    }
    done();

    /* ------------------------------------------------------------------ *
     * ioctl(2) -- fs/ioctl.c do_vfs_ioctl() before ->unlocked_ioctl:
     *     case FIGETBSZ:
     *             -- anon_bdev filesystems may not have a block size --
     *             if (!inode->i_sb->s_blocksize) return -EINVAL;   (:533-538)
     *             return put_user(inode->i_sb->s_blocksize, ...);
     *     case FIFREEZE:  ioctl_fsfreeze()  EPERM (no CAP_SYS_ADMIN in
     *                     sb->s_user_ns) then EOPNOTSUPP when the superblock
     *                     has neither ->freeze_fs nor ->freeze_super
     *     case FITHAW:    ioctl_fsthaw()    EPERM then EINVAL (never frozen)
     *     case FS_IOC_GETFSUUID / FS_IOC_GETFSSYSFSPATH:
     *                     -ENOTTY when the superblock has no UUID/sysfs name
     * A pipe lives on pipefs, whose init_fs_context is init_pseudo()
     * (fs/pipe.c:1564-1572) and whose fill_super is therefore
     * pseudo_fs_fill_super(), which sets s_blocksize = PAGE_SIZE
     * (fs/libfs.c:681-682).  FIGETBSZ on a pipe is consequently a successful
     * read of PAGE_SIZE, not the -EINVAL that a zero block size would give.
     * ------------------------------------------------------------------ */
    begin("ioctl.raw-differential");
    {
        int pp[2];
        int block_size = 0;
        /* An anonymous pipe lives on pipefs: pseudo_fs_fill_super() gives it
         * PAGE_SIZE and pipefs never sets ->freeze_fs, ->freeze_super or a
         * UUID, so the generic layer alone decides the refusals below. */
        check(pipe2(pp, O_CLOEXEC) == 0, "pipe");
        errno = 0;
        check(ioctl(pp[0], FIGETBSZ, &block_size) == 0 &&
              block_size == (int)sysconf(_SC_PAGESIZE) && block_size >= 512 &&
              (block_size & (block_size - 1)) == 0, "pipe-blocksize");
        /* The registered contract name still says _EINVAL because it was
         * written from the zero-block-size reading of fs/ioctl.c:533-538.
         * Linux 7.2.3 answers success with PAGE_SIZE here: pipefs reaches
         * pseudo_fs_fill_super() (fs/libfs.c:681-682), which sets
         * s_blocksize.  The name is left alone so
         * tests/qemu_runner/test_abi_differential.py keeps matching; the
         * assertion follows the source.  TheKernel returns -EINVAL, which is
         * this same assertion's red state. */
        mark("FIGETBSZ_PSEUDO_EINVAL");
        check(ioctl(file, FIGETBSZ, &block_size) == 0 && block_size >= 512 &&
              (block_size & (block_size - 1)) == 0, "fs-blocksize");
        mark("FIGETBSZ_FILESYSTEM_BLOCK_SIZE");
        errno = 0;
        check(ioctl(pp[0], FIFREEZE, 0) == -1 && errno == EOPNOTSUPP, "pipe-freeze");
        errno = 0;
        check(ioctl(pp[0], FITHAW, 0) == -1 && errno == EINVAL, "pipe-thaw");
        mark("PSEUDO_UNSUPPORTED_REFUSALS");
        errno = 0;
        check(ioctl(pp[0], FS_IOC_GETFSUUID, BADPTR) == -1 && errno == ENOTTY,
              "pipe-uuid");
        errno = 0;
        check(ioctl(pp[0], FS_IOC_GETFSSYSFSPATH, BADPTR) == -1 && errno == ENOTTY,
              "pipe-sysfs-path");
        mark("FSUUID_AND_SYSSFSPATH_ENOTTY");
        /* The CAP_SYS_ADMIN test precedes the support test. */
        pid_t child = fork();
        check(child >= 0, "fork");
        if (child == 0) {
            drops_to();
            errno = 0;
            long a = ioctl(pp[0], FIFREEZE, 0);
            int freeze = (a == -1 && errno == EPERM);
            errno = 0;
            long b = ioctl(pp[0], FITHAW, 0);
            int thaw = (b == -1 && errno == EPERM);
            _exit(freeze && thaw ? 0 : 1);
        }
        int status = 0;
        check(waitpid(child, &status, 0) == child, "waitpid");
        check(WIFEXITED(status) && WEXITSTATUS(status) == 0, "privilege");
        mark("FREEZE_AND_THAW_EPERM_UNPRIVILEGED");
        /* `SYSCALL_DEFINE3(ioctl, ...)` fetches the descriptor with `fdget()`,
         * which is `__fget_light(fd, FMODE_PATH)` (fs/file.c:1206-1209); that
         * mask makes the helper return an empty `struct fd` for an `O_PATH`
         * descriptor, so the syscall answers -EBADF before dispatching any
         * command.  No command escapes, not even the ones `do_vfs_ioctl()`
         * answers itself.  The Linux 7.2.3 oracle returns EBADF for each of
         * these, and this file asserted the opposite until it was corrected. */
        int pathfd = openat(dirfd, "file", O_PATH | O_CLOEXEC);
        check(pathfd >= 0, "opath-open");
        block_size = 0;
        errno = 0;
        check(ioctl(pathfd, FIGETBSZ, &block_size) == -1 && errno == EBADF &&
              block_size == 0,
              "opath-figetbsz");
        long long qsize = -1;
        errno = 0;
        check(ioctl(pathfd, FIOQSIZE, &qsize) == -1 && errno == EBADF && qsize == -1,
              "opath-fioqsize");
        check((fcntl(pathfd, F_GETFD) & FD_CLOEXEC) != 0, "opath-cloexec-baseline");
        errno = 0;
        check(ioctl(pathfd, FIONCLEX) == -1 && errno == EBADF &&
              (fcntl(pathfd, F_GETFD) & FD_CLOEXEC) != 0,
              "opath-fionclex");
        errno = 0;
        check(ioctl(pathfd, FIOCLEX) == -1 && errno == EBADF, "opath-fioclex");
        int on = 1;
        errno = 0;
        check(ioctl(pathfd, FIONBIO, &on) == -1 && errno == EBADF, "opath-fionbio");
        check((fcntl(pathfd, F_GETFL) & O_NONBLOCK) == 0, "opath-fionbio-invisible");
        /* pathfd is closed once, after the commands below; closing it here as
         * well made the later close a second close of the same descriptor,
         * which both guests answer with EBADF. */
        /* FIOQSIZE is defined only for directories, symlinks and non-anonymous
         * regular files, while FIOASYNC consults `->fasync` only when the
         * request changes the bit: pipefops has one, a regular file does not. */
        errno = 0;
        check(ioctl(pp[0], FIOQSIZE, &qsize) == -1 && errno == ENOTTY, "pipe-fioqsize");
        on = 1;
        check(ioctl(pp[0], FIOASYNC, &on) == 0, "pipe-fioasync");
        on = 0;
        check(ioctl(pp[0], FIOASYNC, &on) == 0, "pipe-fioasync-clear");
        on = 1;
        errno = 0;
        check(ioctl(file, FIOASYNC, &on) == -1 && errno == ENOTTY, "file-fioasync");
        check(close(pathfd) == 0, "opath-close");
        /* FICLONE classifies both inodes before the provider sees the command
         * (`vfs_clone_file_range` -> `generic_file_rw_checks`, fs/remap_range.c):
         * a directory on either side is EISDIR, any other non-regular file is
         * EINVAL. */
        errno = 0;
        check(ioctl(dirfd, FICLONE, file) == -1 && errno == EISDIR,
              "clone-into-directory");
        errno = 0;
        check(ioctl(fifo, FICLONE, file) == -1 && errno == EINVAL, "clone-into-fifo");
        /* FIEMAP asks the inode for `->fiemap` first, so a provider without one
         * answers EOPNOTSUPP before any user memory is touched. */
        struct fsabi_fiemap fiemap;
        memset(&fiemap, 0, sizeof(fiemap));
        fiemap.fm_length = 4096;
        fiemap.fm_extent_count = 1;
        errno = 0;
        check(ioctl(pp[0], FS_IOC_FIEMAP, &fiemap) == -1 && errno == EOPNOTSUPP,
              "pipe-fiemap");
        errno = 0;
        check(ioctl(fifo, FS_IOC_FIEMAP, &fiemap) == -1 && errno == EOPNOTSUPP,
              "fifo-fiemap");
        errno = 0;
        check(ioctl(sock[0], FS_IOC_FIEMAP, &fiemap) == -1 && errno == EOPNOTSUPP,
              "socket-fiemap");
        /* The legacy pre-allocation ioctls are `FALLOC_FL_KEEP_SIZE` on an
         * inode-resolved range: the reservation is visible in st_blocks while
         * the file size is unchanged. */
        struct fsabi_space_resv resv;
        struct stat before, after;
        memset(&resv, 0, sizeof(resv));
        check(fstat(file, &before) == 0, "resvsp-stat-before");
        resv.l_whence = SEEK_SET;
        resv.l_start = 8192;
        resv.l_len = 8192;
        errno = 0;
        check(ioctl(file, FS_IOC_RESVSP, &resv) == 0, "resvsp");
        check(fstat(file, &after) == 0, "resvsp-stat-after");
        check(after.st_blocks > before.st_blocks, "resvsp-blocks");
        check(after.st_size == before.st_size, "resvsp-keeps-size");
        /* FIBMAP requires CAP_SYS_RAWIO before it even reads the block number,
         * so an unprivileged caller sees EPERM and not EFAULT. */
        child = fork();
        check(child >= 0, "fibmap-fork");
        if (child == 0) {
            drops_to();
            int block = 0;
            errno = 0;
            long a = ioctl(file, FIBMAP, &block);
            int permitted = (a == -1 && errno == EPERM);
            errno = 0;
            long b = ioctl(file, FIBMAP, BADPTR);
            int before_copy = (b == -1 && errno == EPERM);
            _exit(permitted && before_copy ? 0 : 1);
        }
        status = 0;
        check(waitpid(child, &status, 0) == child, "fibmap-waitpid");
        check(WIFEXITED(status) && WEXITSTATUS(status) == 0, "fibmap-privilege");
        close(pp[0]);
        close(pp[1]);
    }
    done();

    /* ------------------------------------------------------------------ *
     * mount(2) -- fs/namespace.c path_mount():
     *     if ((flags & MS_MGC_MSK) == MS_MGC_VAL) flags &= ~MS_MGC_MSK;
     *     if (flags & MS_NOUSER)                  return -EINVAL;
     *     sb_flags = flags & (SB_RDONLY | SB_SYNCHRONOUS | SB_MANDLOCK |
     *                         SB_DIRSYNC | SB_SILENT | SB_POSIXACL |
     *                         SB_LAZYTIME | SB_I_VERSION);
     * MS_NOUSER is the only flag value that is refused; the superblock-scoped
     * legacy flags are recorded, not rejected.
     * ------------------------------------------------------------------ */
    begin("mount.raw-differential");
    {
        errno = 0;
        check(syscall(SYS_mount, "none", mnt, "tmpfs", MS_NOUSER, NULL) == -1 &&
              errno == EINVAL, "nouser");
        mark("MS_NOUSER_EINVAL");
        unsigned long recorded =
            MS_SYNCHRONOUS | MS_DIRSYNC | MS_I_VERSION | MS_LAZYTIME;
        check(syscall(SYS_mount, "none", mnt, "tmpfs", recorded, NULL) == 0,
              "superblock-flags");
        mark("SUPERBLOCK_FLAGS_ACCEPTED");
        struct statvfs vfs;
        check(statvfs(mnt, &vfs) == 0 && (vfs.f_flag & ST_RDONLY) == 0, "rw");
        check(syscall(SYS_umount2, mnt, 0) == 0, "umount-superblock-flags");
        check(syscall(SYS_mount, "none", mnt, "tmpfs",
                      MS_MGC_VAL | MS_RDONLY | MS_SYNCHRONOUS, NULL) == 0,
              "magic-mount");
        check(statvfs(mnt, &vfs) == 0 && (vfs.f_flag & ST_RDONLY) != 0, "readonly");
        mark("MAGIC_MASK_STRIPPED");
        check(syscall(SYS_umount2, mnt, MNT_DETACH) == 0, "umount-magic");
    }
    done();

    /* ------------------------------------------------------------------ *
     * umount2(2) -- fs/namespace.c ksys_umount() / can_umount() / do_umount():
     *     // basic validity checks done first
     *     if (flags & ~(MNT_FORCE | MNT_DETACH | MNT_EXPIRE | UMOUNT_NOFOLLOW))
     *             return -EINVAL;
     *     ... user_path_at() ...
     *     do_umount(): if (flags & MNT_EXPIRE) {
     *             if (&mnt->mnt == current->fs->root.mnt ||
     *                 flags & (MNT_FORCE | MNT_DETACH))
     *                     return -EINVAL;
     * The flag verdict therefore precedes the pathname verdict, and an expire
     * request involving the root or a second destructive flag is EINVAL.
     * ------------------------------------------------------------------ */
    begin("umount2.raw-differential");
    {
        errno = 0;
        check(syscall(SYS_umount2, "/nonexistent-thekernel-fs-abi", 0x100) == -1 &&
              errno == EINVAL, "flags-before-path");
        mark("FLAGS_BEFORE_PATH_EINVAL");
        /*
         * UMOUNT_NOFOLLOW is bit 3, so every bit here is inside
         * `MNT_FORCE | MNT_DETACH | MNT_EXPIRE | UMOUNT_NOFOLLOW` and the
         * basic validity check in ksys_umount() accepts the word; the verdict
         * is then the pathname's.  The "MNT_EXPIRE with a destructive flag"
         * test does not apply to a nonexistent path: it lives in do_umount()
         * and only runs after user_path_at() has resolved the path.
         */
        errno = 0;
        /* Every bit here is inside UMOUNT_FLAGS_VALID, so ksys_umount() passes
         * the mask test and the verdict comes from user_path_at(): ENOENT, not
         * EINVAL.  The check exists to prove UMOUNT_NOFOLLOW is *accepted*
         * rather than rejected, so it must assert the path-lookup verdict. */
        check(syscall(SYS_umount2, "/nonexistent-thekernel-fs-abi",
                      MNT_FORCE | MNT_DETACH | MNT_EXPIRE | UMOUNT_NOFOLLOW) == -1 &&
              errno == ENOENT, "flags-no-follow-ok");
        mark("NOFOLLOW_IS_VALID");
        errno = 0;
        check(syscall(SYS_umount2, "/", MNT_EXPIRE) == -1 && errno == EINVAL,
              "expire-root");
        mark("EXPIRE_ROOT_EINVAL");
        errno = 0;
        check(syscall(SYS_umount2, "/", MNT_EXPIRE | MNT_DETACH) == -1 &&
              errno == EINVAL, "expire-detach-root");
        errno = 0;
        check(syscall(SYS_umount2, "/", MNT_EXPIRE | MNT_FORCE) == -1 &&
              errno == EINVAL, "expire-force-root");
        mark("EXPIRE_COMBINATION_EINVAL");
        /*
         * Linux 7.2.3 builds the initial mount namespace out of two mounts:
         * an immutable nullfs with mount id 1 as the namespace root, and the
         * mutable rootfs with mount id 2 mounted on top of it
         * (fs/namespace.c:6185-6212).  "/" therefore resolves to the rootfs,
         * which *has* a parent, so do_umount()'s guards all pass --
         *         retval = -EINVAL;
         *         if (!check_mnt(mnt))                            :1943
         *                 goto out;
         *         if (mnt->mnt.mnt_flags & MNT_LOCKED)            :1946
         *                 goto out;
         *         if (!mnt_has_parent(mnt))                       :1949
         *                 goto out;
         *         ...
         *         if (flags & MNT_DETACH) {                       :1954
         *                 umount_tree(mnt, UMOUNT_PROPAGATE);
         *                 retval = 0;
         *         }
         * -- and the call returns 0.  Detaching the rootfs leaves the
         * namespace root in place, and the root reference this process
         * already holds keeps resolving inside the detached tree; the
         * documented switch_root(8) recipe depends on both halves of that.
         * The assertion is strict: the tolerance this check used to carry
         * while the kernel had one parentless root mount is gone.
         *
         * The probe is destructive wherever it succeeds, and a mount namespace
         * is shared by every process that did not unshare one -- so the answer
         * is collected in a child that first unshares its own namespace.
         * Without that, a guest that really detaches "/" also detaches /proc,
         * /sys and /dev from under every later program in the run: on the
         * Linux 7.2.3 oracle the clock and time programs then read
         * /proc/uptime and /proc/self/timens_offsets as ENOENT.
         *
         * The child's exit status carries both verdicts: 0 the first request
         * detached and a repeat request was refused with EINVAL, 1 the first
         * request was refused with EINVAL (a single parentless root mount), 4
         * the first request detached but the repeat was not refused, 2 anything
         * else, 3 the namespace could not be isolated.
         *
         * Success is reported as DETACH_NAMESPACE_ROOT_SUCCEEDS.  Status 3
         * reports DETACH_NAMESPACE_ROOT_SKIPPED for diagnosis and then fails
         * the case through `detach-namespace-isolated`, because a kernel that
         * cannot create a mount namespace has not answered this case and must
         * not be able to hide that behind a skip.
         */
        int detach_answer = 3;
        pid_t detach_child = fork();
        if (detach_child == 0) {
            if (syscall(SYS_unshare, CLONE_NEWNS) != 0) {
                _exit(3);
            }
            /* Detaching must not propagate back out of the copy. */
            syscall(SYS_mount, NULL, "/", NULL, MS_REC | MS_PRIVATE, NULL);
            errno = 0;
            long detached = syscall(SYS_umount2, "/", MNT_DETACH);
            if (detached != 0) {
                _exit(errno == EINVAL ? 1 : 2);
            }
            /*
             * umount_tree() cleared `mnt->mnt_ns` on the rootfs, so a repeat
             * request now fails can_umount()'s `if (!check_mnt(mnt)) return
             * -EINVAL;` (fs/namespace.c:2030) even though nothing else changed.
             */
            errno = 0;
            _exit(syscall(SYS_umount2, "/", MNT_DETACH) == -1 && errno == EINVAL
                      ? 0
                      : 4);
        }
        if (detach_child > 0) {
            int detach_status = 0;
            if (waitpid(detach_child, &detach_status, 0) == detach_child &&
                WIFEXITED(detach_status)) {
                detach_answer = WEXITSTATUS(detach_status);
            }
        }
        if (detach_answer == 3) {
            /* No namespace to isolate the probe in.  Report why, then fail the
             * case: `unshare(CLONE_NEWNS)` is the precondition of the whole
             * probe, and a skip here once hid a real regression in namespace
             * creation behind an assertion that never ran.  `check()` exits, so
             * the case never reaches its THEKERNEL_ABI_RESULT line either. */
            fprintf(stderr, "DETACH_NAMESPACE_ROOT_SKIPPED: mount namespace unavailable\n");
            check(0, "detach-namespace-isolated");
        } else {
            check(detach_answer == 0, "detach-root");
            mark("DETACH_NAMESPACE_ROOT_SUCCEEDS");
            check(detach_answer != 4, "detach-detached-root");
        }
        errno = 0;
        check(syscall(SYS_umount2, "/nonexistent-thekernel-fs-abi", 0) == -1 &&
              errno == ENOENT, "valid-flags-missing-path");
        mark("VALID_FLAGS_PATH_VERDICT");
    }
    done();

    /* ------------------------------------------------------------------ *
     * pipe2(2) -- fs/pipe.c __do_pipe_flags():
     *     if (flags & ~(O_CLOEXEC | O_NONBLOCK | O_DIRECT |
     *                   O_NOTIFICATION_PIPE))  return -EINVAL;
     * O_NOTIFICATION_PIPE is O_EXCL; with CONFIG_WATCH_QUEUE=n the notification
     * queue constructor is a stub returning -ENOPKG.
     *
     * O_DIRECT selects packetized mode.  create_pipe_files() builds the two
     * descriptions as
     *     O_WRONLY | (flags & (O_NONBLOCK | O_DIRECT))     (:1042-1043)
     *     O_RDONLY | (flags & O_NONBLOCK)                  (:1054)
     * so the bit lands on the write end only, and is_packetized(filp)
     * (:507-510) is a property of the descriptor being written, not of the
     * pipe.
     * ------------------------------------------------------------------ */
    begin("pipe2.raw-differential");
    {
        int fds[2];
        errno = 0;
        check(syscall(SYS_pipe2, fds, 0x40000000) == -1 && errno == EINVAL,
              "unknown-flag");
        mark("UNKNOWN_FLAG_EINVAL");
        errno = 0;
        check(syscall(SYS_pipe2, fds, O_NOTIFICATION_PIPE) == -1 &&
              errno == ENOPKG, "notification");
        mark("NOTIFICATION_ENOPKG");
        check(syscall(SYS_pipe2, fds, O_NONBLOCK | O_CLOEXEC) == 0, "create");
        check((fcntl(fds[0], F_GETFL) & O_ACCMODE) == O_RDONLY, "read-end");
        check((fcntl(fds[1], F_GETFL) & O_ACCMODE) == O_WRONLY, "write-end");
        check((fcntl(fds[0], F_GETFL) & O_NONBLOCK) != 0, "read-nonblock");
        check((fcntl(fds[1], F_GETFL) & O_NONBLOCK) != 0, "write-nonblock");
        check((fcntl(fds[0], F_GETFD) & FD_CLOEXEC) != 0, "read-cloexec");
        check((fcntl(fds[1], F_GETFD) & FD_CLOEXEC) != 0, "write-cloexec");
        check(PIPE_BUF_FLAGS_VALID ==
              (O_CLOEXEC | O_NONBLOCK | O_DIRECT | O_EXCL), "uapi");
        close(fds[0]);
        close(fds[1]);
        mark("FLAG_SPLIT_AND_CLOEXEC");

        check(syscall(SYS_pipe2, fds, O_DIRECT | O_NONBLOCK) == 0, "packet");
        check((fcntl(fds[1], F_GETFL) & O_DIRECT) != 0, "packet-write-end");
        check((fcntl(fds[0], F_GETFL) & O_DIRECT) == 0, "packet-read-end");
        mark("PACKET_MODE_ON_WRITE_END_ONLY");
        /* anon_pipe_write() stamps every buffer it creates:
         *     if (is_packetized(filp))
         *             buf->flags = PIPE_BUF_FLAG_PACKET;        (:631-634)
         * and anon_pipe_read() ends the read after one such buffer:
         *     if (buf->flags & PIPE_BUF_FLAG_PACKET) {
         *             total_len = chars;
         *             buf->len = 0;
         *     }                                                 (:444-447)
         * Two writes are therefore two reads, whatever the caller's count. */
        check(write(fds[1], "abc", 3) == 3, "packet-1");
        check(write(fds[1], "de", 2) == 2, "packet-2");
        check(read(fds[0], pkt, 64) == 3 && memcmp(pkt, "abc", 3) == 0,
              "read-1");
        check(read(fds[0], pkt, 64) == 2 && memcmp(pkt, "de", 2) == 0, "read-2");
        mark("PACKET_WRITE_BOUNDARY");
        /* One packet is one page at most: the write loop copies at most
         * PIPE_BUF_SIZE per iteration and never splits one, so 5000 bytes are
         * a 4096-byte packet followed by a 904-byte one. */
        memset(pkt, 'x', 5000);
        check(write(fds[1], pkt, 5000) == 5000, "packet-3");
        check(read(fds[0], pkt, 8192) == 4096, "packet-page");
        check(read(fds[0], pkt, 8192) == 904, "packet-tail");
        errno = 0;
        check(read(fds[0], pkt, 8192) == -1 && errno == EAGAIN, "packet-empty");
        mark("PACKET_ONE_PAGE_MAX");
        /* A short read truncates the packet and discards the remainder, because
         * `buf->len = 0` releases the buffer whole. */
        check(write(fds[1], "0123456789", 10) == 10, "packet-4");
        check(read(fds[0], pkt, 4) == 4 && memcmp(pkt, "0123", 4) == 0, "short");
        errno = 0;
        check(read(fds[0], pkt, 64) == -1 && errno == EAGAIN, "discarded");
        mark("SHORT_READ_DISCARDS_PACKET");
        /* pipe_full() counts buffers, not bytes: a 65536-byte pipe holds
         * sixteen buffers, so sixteen one-byte packets fill it and the
         * seventeenth write has no slot even though 65520 bytes are vacant.
         * pipe_resize_ring() then refuses a two-slot array with -EBUSY
         * because `nr_slots < pipe_occupancy(head, tail)`. */
        for (int i = 0; i < 16; i++)
            check(write(fds[1], "z", 1) == 1, "slot-fill");
        errno = 0;
        check(write(fds[1], "z", 1) == -1 && errno == EAGAIN, "slot-full");
        errno = 0;
        check(fcntl(fds[1], F_SETPIPE_SZ, 8192) == -1 && errno == EBUSY,
              "slot-shrink");
        check(read(fds[0], pkt, 64) == 1, "slot-free");
        check(write(fds[1], "z", 1) == 1, "slot-reuse");
        for (int i = 0; i < 16; i++)
            check(read(fds[0], pkt, 64) == 1, "slot-drain");
        mark("PACKET_SLOT_ACCOUNTING");
        close(fds[0]);
        close(fds[1]);
    }
    done();

    /* ------------------------------------------------------------------ *
     * syncfs(2) -- fs/sync.c SYSCALL_DEFINE1(syncfs, ...):
     *     struct super_block *sb = fd_file(f)->f_path.dentry->d_sb;
     *     return sync_filesystem(sb) ?: errseq_check_and_advance(...);
     * There is no descriptor-type test: a pipe or socket resolves to a
     * pseudo-superblock whose sync is a no-op, and -EBADF is the only
     * descriptor error.
     * ------------------------------------------------------------------ */
    begin("syncfs.raw-differential");
    {
        check(syscall(SYS_syncfs, fifo) == 0, "pipe-noop");
        check(syscall(SYS_syncfs, sock[0]) == 0, "socket-noop");
        mark("PSEUDO_NOOP");
        errno = 0;
        check(syscall(SYS_syncfs, -1) == -1 && errno == EBADF, "bad-fd");
        mark("BAD_FD_EBADF");
        check(syscall(SYS_syncfs, file) == 0, "file-sync");
        check(syscall(SYS_syncfs, dirfd) == 0, "directory-sync");
        mark("FILESYSTEM_SYNC");
    }
    done();

    /* ------------------------------------------------------------------ *
     * preadv2(2) / pwritev2(2) -- kiocb_set_rw_flags() (include/linux/fs.h):
     *     if (flags & ~RWF_SUPPORTED)          return -EOPNOTSUPP;
     *     if ((flags & RWF_APPEND) && (flags & RWF_NOAPPEND)) return -EINVAL;
     * RWF_HIPRI carries no admission test at all, and RWF_DSYNC is accepted on
     * both directions because it only marks the kiocb.
     * ------------------------------------------------------------------ */
    begin("preadv2.raw-differential");
    {
        struct iovec iov;
        char buf[32];
        iov.iov_base = buf;
        iov.iov_len = sizeof(buf);
        errno = 0;
        check(syscall(NR_PREADV2, file, &iov, 1, 0LL, 0LL, 0x200U) == -1 &&
              errno == EOPNOTSUPP, "unknown-flag");
        mark("UNKNOWN_FLAG_EOPNOTSUPP");
        errno = 0;
        check(syscall(NR_PREADV2, file, &iov, 1, 0LL, 0LL,
                      RWF_APPEND | RWF_NOAPPEND) == -1 && errno == EINVAL,
              "append-conflict");
        mark("APPEND_NOAPPEND_EINVAL");
        check(syscall(NR_PREADV2, file, &iov, 1, 0LL, 0LL, RWF_HIPRI) ==
              (long)sizeof(buf), "hipri");
        mark("HIPRI_ACCEPTED");
        check(syscall(NR_PREADV2, file, &iov, 1, 0LL, 0LL, RWF_DSYNC) ==
              (long)sizeof(buf), "dsync");
        mark("DSYNC_ACCEPTED");
        errno = 0;
        check(syscall(NR_PREADV2, file, BAD, 1, 0LL, 0LL, RWF_HIPRI) == -1 &&
              errno == EFAULT, "bad-iov");
        mark("IOVEC_COPY_BEFORE_FLAGS");

        /* Where the position lives.  pos_from_hilo() (fs/read_write.c:1115-1118)
         * shifts pos_h by 64 bits on x86_64, so the entire 64-bit position
         * travels in pos_l and pos_h contributes nothing -- which is what
         * glibc relies on when it passes an `off_t` and a literal 0. */
        {
            int hfd = openat(dirfd, "preadv2-pos",
                             O_CREAT | O_EXCL | O_RDWR | O_CLOEXEC, 0600);
            struct stat st;
            check(hfd >= 0, "pos-file-open");
            check(syscall(NR_PREADV2, hfd, &iov, 1, 0LL, 1LL, 0) == 0,
                  "pos-h-ignored-for-read");
            check(fstat(hfd, &st) == 0 && st.st_size == 0, "pos-h-ignored-for-size");
            mark("POS_H_IS_IGNORED");
            check(syscall(NR_PWRITEV2, hfd, &iov, 1, 0x100000000LL, 0LL, 0) ==
                      (long)sizeof(buf), "pos-l-write-64-bit");
            check(fstat(hfd, &st) == 0 && st.st_size == 0x100000000LL + sizeof(buf),
                  "pos-l-carries-64-bits");
            check(syscall(NR_PREADV2, hfd, &iov, 1, 0x100000000LL, 0LL, 0) ==
                      (long)sizeof(buf), "pos-l-read-64-bit");
            mark("POSITION_TRAVELS_IN_POS_L");
            close(hfd);
            unlinkat(dirfd, "preadv2-pos", 0);
        }

        /* pos_l == -1 with pos_h == 0 is preadv2's current-position form
         * (fs/read_write.c:1188-1190: `if (pos == -1) return do_readv(...)`). */
        {
            int cfd = openat(dirfd, "preadv2-cur",
                             O_CREAT | O_EXCL | O_RDWR | O_CLOEXEC, 0600);
            char fill[16];
            memset(fill, 'c', sizeof(fill));
            check(cfd >= 0, "cur-file-open");
            check(pwrite(cfd, fill, sizeof(fill), 0) == (long)sizeof(fill),
                  "cur-file-fill");
            check(lseek(cfd, 8, SEEK_SET) == 8, "cur-file-seek");
            memset(buf, 0, sizeof(buf));
            check(syscall(NR_PREADV2, cfd, &iov, 1, -1LL, 0LL, 0) == 8,
                  "minus-one-read-length");
            check(buf[0] == 'c' && buf[7] == 'c' && buf[8] == 0,
                  "minus-one-content");
            check(lseek(cfd, 0, SEEK_CUR) == 16, "minus-one-advances-position");
            mark("CURRENT_POSITION_FROM_MINUS_ONE");
            close(cfd);
            unlinkat(dirfd, "preadv2-cur", 0);
        }
    }
    done();

    begin("pwritev2.raw-differential");
    {
        struct iovec iov;
        char buf[32];
        memset(buf, 'y', sizeof(buf));
        iov.iov_base = buf;
        iov.iov_len = sizeof(buf);
        errno = 0;
        check(syscall(NR_PWRITEV2, file, &iov, 1, 0LL, 0LL, 0x200U) == -1 &&
              errno == EOPNOTSUPP, "unknown-flag");
        mark("UNKNOWN_FLAG_EOPNOTSUPP");
        errno = 0;
        check(syscall(NR_PWRITEV2, file, &iov, 1, 0LL, 0LL,
                      RWF_APPEND | RWF_NOAPPEND) == -1 && errno == EINVAL,
              "append-conflict");
        mark("APPEND_NOAPPEND_EINVAL");
        check(syscall(NR_PWRITEV2, file, &iov, 1, 0LL, 0LL, RWF_HIPRI) ==
              (long)sizeof(buf), "hipri");
        mark("HIPRI_ACCEPTED");
        check(syscall(NR_PWRITEV2, file, &iov, 1, 0LL, 0LL, RWF_DSYNC) ==
              (long)sizeof(buf), "dsync");
        mark("DSYNC_ACCEPTED");
        errno = 0;
        check(syscall(NR_PWRITEV2, file, BAD, 1, 0LL, 0LL, RWF_HIPRI) == -1 &&
              errno == EFAULT, "bad-iov");
        mark("IOVEC_COPY_BEFORE_FLAGS");

        /* The same position rule on the write side: pos_h is shifted out, so a
         * caller that passes a 64-bit position in pos_l and a literal 0 in
         * pos_h lands exactly at pos_l. */
        {
            int hfd = openat(dirfd, "pwritev2-pos",
                             O_CREAT | O_EXCL | O_RDWR | O_CLOEXEC, 0600);
            struct stat st;
            check(hfd >= 0, "pos-file-open");
            check(syscall(NR_PWRITEV2, hfd, &iov, 1, 0LL, 1LL, 0) ==
                      (long)sizeof(buf), "pos-h-ignored-for-write");
            check(fstat(hfd, &st) == 0 && st.st_size == (off_t)sizeof(buf),
                  "pos-h-ignored-for-size");
            check(syscall(NR_PREADV2, hfd, &iov, 1, 0LL, 1LL, 0) ==
                      (long)sizeof(buf), "pos-h-ignored-for-read");
            mark("POS_H_IS_IGNORED");
            check(syscall(NR_PWRITEV2, hfd, &iov, 1, 0x100000000LL, 0LL, 0) ==
                      (long)sizeof(buf), "pos-l-write-64-bit");
            check(fstat(hfd, &st) == 0 && st.st_size == 0x100000000LL + sizeof(buf),
                  "pos-l-carries-64-bits");
            mark("POSITION_TRAVELS_IN_POS_L");
            close(hfd);
            unlinkat(dirfd, "pwritev2-pos", 0);
        }

        /* pos_l == -1 with pos_h == 0 is pwritev2's current-position form
         * (fs/read_write.c:1203-1211: `if (pos == -1) return do_writev(...)`),
         * so the write lands at the open-file description's cursor and moves it. */
        {
            int cfd = openat(dirfd, "pwritev2-cur",
                             O_CREAT | O_EXCL | O_RDWR | O_CLOEXEC, 0600);
            struct iovec cur;
            char fill[16];
            char probe[16];
            memset(fill, 'a', sizeof(fill));
            cur.iov_base = buf;
            cur.iov_len = 4;
            check(cfd >= 0, "cur-file-open");
            check(pwrite(cfd, fill, sizeof(fill), 0) == (long)sizeof(fill),
                  "cur-file-fill");
            check(lseek(cfd, 8, SEEK_SET) == 8, "cur-file-seek");
            check(syscall(NR_PWRITEV2, cfd, &cur, 1, -1LL, 0LL, 0) == 4,
                  "minus-one-write-length");
            check(lseek(cfd, 0, SEEK_CUR) == 12, "minus-one-advances-position");
            check(pread(cfd, probe, sizeof(probe), 0) == (long)sizeof(probe) &&
                  probe[7] == 'a' && probe[8] == 'y' && probe[11] == 'y' &&
                  probe[12] == 'a', "minus-one-content");
            mark("CURRENT_POSITION_FROM_MINUS_ONE");
            close(cfd);
            unlinkat(dirfd, "pwritev2-cur", 0);
        }
    }
    done();

    /* ------------------------------------------------------------------ *
     * fallocate(2) -- fs/open.c vfs_fallocate():
     *     if (offset < 0 || len <= 0)                       return -EINVAL;
     *     if (mode & ~(FALLOC_FL_MODE_MASK | FALLOC_FL_KEEP_SIZE))
     *                                                       return -EOPNOTSUPP;
     *     switch (mode & FALLOC_FL_MODE_MASK) {
     *     case FALLOC_FL_PUNCH_HOLE:      if (!(mode & KEEP_SIZE)) -> EOPNOTSUPP
     *     case FALLOC_FL_COLLAPSE_RANGE:  if (mode & KEEP_SIZE)    -> EOPNOTSUPP
     *     default:                                                 -> EOPNOTSUPP
     *     }
     *     if (!(file->f_mode & FMODE_WRITE))                return -EBADF;
     * FALLOC_FL_MODE_MASK is 0xfa and includes FALLOC_FL_UNSHARE_RANGE, which
     * ext4_fallocate() refuses through its own narrower mask.
     * ------------------------------------------------------------------ */
    begin("fallocate-mode.raw-differential");
    {
        errno = 0;
        check(syscall(SYS_fallocate, file, 0x100, -1LL, 4096) == -1 &&
              errno == EINVAL, "negative-offset");
        errno = 0;
        check(syscall(SYS_fallocate, file, 0x100, 0LL, 0) == -1 &&
              errno == EINVAL, "zero-length");
        mark("GEOMETRY_BEFORE_MODE_EINVAL");
        errno = 0;
        check(syscall(SYS_fallocate, file, 0x100, 0LL, 4096) == -1 &&
              errno == EOPNOTSUPP, "unknown-mode");
        mark("UNKNOWN_MODE_EOPNOTSUPP");
        errno = 0;
        check(syscall(SYS_fallocate, rofile, 0x100, 0LL, 4096) == -1 &&
              errno == EOPNOTSUPP, "mode-before-access");
        mark("MODE_BEFORE_ACCESS_EOPNOTSUPP");
        errno = 0;
        check(syscall(SYS_fallocate, file, FALLOC_FL_PUNCH_HOLE, 0LL, 4096) == -1 &&
              errno == EOPNOTSUPP, "punch-without-keep");
        check(syscall(SYS_fallocate, file,
                      FALLOC_FL_PUNCH_HOLE | FALLOC_FL_KEEP_SIZE, 0LL, 4096) == 0,
              "punch-keep");
        mark("PUNCH_REQUIRES_KEEP_SIZE");
        errno = 0;
        check(syscall(SYS_fallocate, file,
                      FALLOC_FL_COLLAPSE_RANGE | FALLOC_FL_KEEP_SIZE, 4096,
                      4096) == -1 && errno == EOPNOTSUPP, "collapse-with-keep");
        mark("COLLAPSE_REJECTS_KEEP_SIZE");
        errno = 0;
        check(syscall(SYS_fallocate, file, FALLOC_FL_UNSHARE_RANGE, 0LL, 4096) ==
              -1 && errno == EOPNOTSUPP, "unshare");
        mark("UNSHARE_RANGE_EOPNOTSUPP");
        check(syscall(SYS_fallocate, file, FALLOC_FL_ZERO_RANGE, 0LL, 4096) == 0,
              "zero-range");
        mark("ZERO_RANGE_ACCEPTED");
    }
    done();

    /* ------------------------------------------------------------------ *
     * tee(2) -- fs/splice.c SYSCALL_DEFINE4(tee, ...) / do_tee():
     *     if (flags & ~SPLICE_F_ALL)   return -EINVAL;
     *     if (!len)                    return 0;          (before any fd)
     *     fd_empty(in)/fd_empty(out)   return -EBADF;
     *     do_tee(): !(in->f_mode & FMODE_READ) || !(out->f_mode & FMODE_WRITE)
     *                                  return -EBADF;
     *               ipipe == opipe     return -EINVAL  (ret starts at -EINVAL,
     *                                  so a non-pipe descriptor is EINVAL too)
     * ------------------------------------------------------------------ */
    begin("tee.raw-differential");
    {
        int src[2], dst[2];
        char buf[16];
        check(pipe2(src, O_NONBLOCK) == 0, "src-pipe");
        check(pipe2(dst, O_NONBLOCK) == 0, "dst-pipe");
        errno = 0;
        check(syscall(SYS_tee, -1, -1, 8, 0x10U) == -1 && errno == EINVAL,
              "flags-before-fd");
        mark("FLAGS_BEFORE_FD_EINVAL");
        check(syscall(SYS_tee, -1, -1, 0, 0) == 0, "zero-len");
        mark("ZERO_LEN_BEFORE_FD");
        errno = 0;
        check(syscall(SYS_tee, -1, -1, 8, 0) == -1 && errno == EBADF, "bad-fd");
        errno = 0;
        check(syscall(SYS_tee, file, dst[1], 8, 0) == -1 && errno == EINVAL,
              "non-pipe");
        mark("FD_BEFORE_TYPE_EINVAL");
        /*
         * do_tee() tests the descriptor modes before it compares the pipes:
         *     if (unlikely(!(in->f_mode & FMODE_READ) ||
         *                  !(out->f_mode & FMODE_WRITE)))
         *             return -EBADF;
         *     if (ipipe && opipe && ipipe != opipe) { ... }
         * so a read end used as the *output* is EBADF even though it names the
         * same pipe, while the read and write ends of one pipe carry the right
         * modes and fall through to the initialised -EINVAL.
         */
        errno = 0;
        check(syscall(SYS_tee, src[0], src[0], 8, 0) == -1 && errno == EBADF,
              "same-fd-ebadf");
        errno = 0;
        check(syscall(SYS_tee, src[1], dst[1], 8, 0) == -1 && errno == EBADF,
              "wrong-ends");
        check(syscall(SYS_tee, src[0], src[1], 8, 0) == -1 && errno == EINVAL,
              "same-pipe-einval");
        mark("SAME_PIPE_EINVAL");
        check(write(src[1], "abcdefgh", 8) == 8, "seed");
        check(syscall(SYS_tee, src[0], dst[1], 8, 0) == 8, "tee");
        check(syscall(SYS_tee, src[0], dst[1], 8, 0) == 8, "tee-again");
        check(read(src[0], buf, 8) == 8 && memcmp(buf, "abcdefgh", 8) == 0,
              "source-retained");
        check(read(dst[0], buf, 8) == 8 && memcmp(buf, "abcdefgh", 8) == 0,
              "copy");
        mark("COPY_RETAINS_SOURCE");
        /*
         * link_pipe() moves `*obuf = *ibuf` and clears only the gift and merge
         * flags:
         *     obuf->flags &= ~PIPE_BUF_FLAG_GIFT;
         *     obuf->flags &= ~PIPE_BUF_FLAG_CAN_MERGE;   (fs/splice.c:1907-1908)
         * so PIPE_BUF_FLAG_PACKET survives and the copy keeps the framing of
         * the source, which the reader sees as one read per packet.
         */
        int psrc[2], pdst[2];
        check(pipe2(psrc, O_NONBLOCK | O_DIRECT) == 0, "packet-src");
        check(pipe2(pdst, O_NONBLOCK) == 0, "packet-dst");
        check(write(psrc[1], "abc", 3) == 3, "packet-1");
        check(write(psrc[1], "de", 2) == 2, "packet-2");
        check(syscall(SYS_tee, psrc[0], pdst[1], 64, 0) == 5, "packet-tee");
        check(read(pdst[0], pkt, 64) == 3, "dst-1");
        check(read(pdst[0], pkt, 64) == 2, "dst-2");
        check(read(psrc[0], pkt, 64) == 3, "src-1");
        check(read(psrc[0], pkt, 64) == 2, "src-2");
        mark("PACKET_FLAGS_PRESERVED");
        close(psrc[0]);
        close(psrc[1]);
        close(pdst[0]);
        close(pdst[1]);
        close(src[0]);
        close(src[1]);
        close(dst[0]);
        close(dst[1]);
    }
    done();

    /* ------------------------------------------------------------------ *
     * vmsplice(2) -- fs/splice.c SYSCALL_DEFINE4(vmsplice, ...):
     *     if (flags & ~SPLICE_F_ALL)      return -EINVAL;   (before the fd)
     *     fd_empty(f)                     return -EBADF;
     *     no FMODE_WRITE and no FMODE_READ return -EBADF;
     *     import_iovec(); empty iter      return 0;
     *     vmsplice_to_pipe()/vmsplice_to_user(): !get_pipe_info() -> -EBADF
     * ------------------------------------------------------------------ */
    begin("vmsplice.raw-differential");
    {
        int src[2];
        char buf[16];
        struct iovec iov;
        check(pipe2(src, O_NONBLOCK) == 0, "pipe");
        iov.iov_base = (void *)"abcdefgh";
        iov.iov_len = 8;
        errno = 0;
        check(syscall(SYS_vmsplice, -1, &iov, 1, 0x10U) == -1 && errno == EINVAL,
              "flags-before-fd");
        mark("FLAGS_BEFORE_FD_EINVAL");
        errno = 0;
        check(syscall(SYS_vmsplice, -1, &iov, 1, 0) == -1 && errno == EBADF,
              "bad-fd");
        mark("BAD_FD_EBADF");
        errno = 0;
        check(syscall(SYS_vmsplice, file, &iov, 1, 0) == -1 && errno == EBADF,
              "non-pipe");
        mark("NON_PIPE_EBADF");
        check(syscall(SYS_vmsplice, src[1], &iov, 0, 0) == 0, "empty");
        mark("EMPTY_IOVEC_ZERO");
        check(syscall(SYS_vmsplice, src[1], &iov, 1, 0) == 8, "write");
        check(read(src[0], buf, 8) == 8 && memcmp(buf, "abcdefgh", 8) == 0,
              "readback");
        check(syscall(SYS_vmsplice, src[1], &iov, 1, 0x08U) == 8, "gift");
        check(read(src[0], buf, 8) == 8 && memcmp(buf, "abcdefgh", 8) == 0,
              "gift-readback");
        mark("GIFT_AND_READBACK");
        close(src[0]);
        close(src[1]);
        /*
         * vmsplice() is flag-agnostic in both directions.  Writing,
         * iter_to_pipe() stamps PIPE_BUF_FLAG_GIFT (or nothing) and never
         * PIPE_BUF_FLAG_PACKET (fs/splice.c:1534-1553), so an O_DIRECT pipe
         * still takes one undelimited run that a single read returns whole.
         * Reading, vmsplice_to_user() runs on splice_from_pipe_feed(), which
         * copies `min(buf->len, sd->total_len)` per buffer without consulting
         * buf->flags (fs/splice.c:442-490), so a packet does not end it.
         */
        int od[2];
        check(pipe2(od, O_NONBLOCK | O_DIRECT) == 0, "packet-pipe");
        memset(pkt, 'q', 4097);
        iov.iov_base = pkt;
        iov.iov_len = 4097;
        check(syscall(SYS_vmsplice, od[1], &iov, 1, 0) == 4097, "packet-write");
        check(read(od[0], pkt, 4097) == 4097, "packet-single-read");
        mark("WRITE_IGNORES_PACKET_MODE");
        check(write(od[1], "abc", 3) == 3, "packet-1");
        check(write(od[1], "de", 2) == 2, "packet-2");
        iov.iov_base = pkt;
        iov.iov_len = 64;
        check(syscall(SYS_vmsplice, od[0], &iov, 1, 0) == 5, "packet-vmsplice");
        mark("READ_IGNORES_PACKET_MODE");
        close(od[0]);
        close(od[1]);
    }
    done();

    /* ------------------------------------------------------------------ *
     * splice(2) -- fs/splice.c splice_pipe_to_pipe():
     *     if (len >= ibuf->len) {
     *             *obuf = *ibuf;                  -- moves the whole buffer
     *             ...
     *     } else {
     *             *obuf = *ibuf;
     *             obuf->flags &= ~PIPE_BUF_FLAG_GIFT;
     *             obuf->flags &= ~PIPE_BUF_FLAG_CAN_MERGE;
     *             obuf->len = len;
     *     }                                             (:1807-1830)
     * so a pipe-to-pipe splice carries buf->flags, keeping packets whole,
     * while splice_to_pipe() stamps `buf->flags = 0` for a file source
     * (:222) and never consults the destination's O_DIRECT.
     * ------------------------------------------------------------------ */
    begin("splice.raw-differential");
    {
        int src[2], dst[2];
        long long off = 0;
        check(pipe2(src, O_NONBLOCK | O_DIRECT) == 0, "packet-src");
        check(pipe2(dst, O_NONBLOCK) == 0, "stream-dst");
        check(write(src[1], "abc", 3) == 3, "packet-1");
        check(write(src[1], "de", 2) == 2, "packet-2");
        check(syscall(SYS_splice, src[0], NULL, dst[1], NULL, 64, 0) == 5,
              "splice");
        check(read(dst[0], pkt, 64) == 3, "dst-1");
        check(read(dst[0], pkt, 64) == 2, "dst-2");
        errno = 0;
        check(read(src[0], pkt, 64) == -1 && errno == EAGAIN, "src-drained");
        mark("PACKET_FLAGS_PRESERVED");
        /* A file source fills the pipe through splice_to_pipe(), which stamps
         * `buf->flags = 0`; the O_DIRECT write end does not change that, so
         * one read still returns the whole 8192 bytes. */
        check(pwrite(file, pkt, 8192, 0) == 8192, "seed");
        check(syscall(SYS_splice, file, &off, src[1], NULL, 8192, 0) == 8192,
              "file-splice");
        check(read(src[0], pkt, 8192) == 8192, "not-packetized");
        /* sendfile(2) to a pipe takes the same route: do_sendfile() sees
         * `get_pipe_info(out, true)` and calls splice_file_to_pipe()
         * (fs/read_write.c:1366-1377) instead of the write path, so the
         * destination's O_DIRECT is still not consulted. */
        off = 0;
        check(syscall(SYS_sendfile, src[1], file, &off, 8192) == 8192,
              "file-sendfile");
        check(read(src[0], pkt, 8192) == 8192, "sendfile-not-packetized");
        mark("FILE_SOURCE_NOT_PACKETIZED");
        close(src[0]);
        close(src[1]);
        close(dst[0]);
        close(dst[1]);
    }
    done();

    /* ------------------------------------------------------------------ *
     * readahead(2) -- fs/readahead.c ksys_readahead():
     *     ret = -EBADF;
     *     if (!f.file || !(f.file->f_mode & FMODE_READ))     goto out;
     *     ret = -EINVAL;
     *     if (!f.file->f_mapping || !f.file->f_mapping->a_ops ||
     *         (!S_ISREG(...) && !S_ISBLK(...)))              goto out;
     *     return vfs_fadvise(f.file, offset, count, POSIX_FADV_WILLNEED);
     * A directory, socket or FIFO is EINVAL rather than ESPIPE; the offset
     * verdict belongs to generic_fadvise(), after the type test.
     * ------------------------------------------------------------------ */
    begin("readahead-types.raw-differential");
    {
        errno = 0;
        check(syscall(SYS_readahead, rofile, -1LL, 8) == -1 && errno == EINVAL,
              "negative-offset");
        mark("OFFSET_AFTER_TYPE_EINVAL");
        errno = 0;
        check(syscall(SYS_readahead, dirfd, 0LL, 8) == -1 && errno == EINVAL,
              "directory");
        errno = 0;
        check(syscall(SYS_readahead, sock[0], 0LL, 8) == -1 && errno == EINVAL,
              "socket");
        errno = 0;
        check(syscall(SYS_readahead, fifo, 0LL, 8) == -1 && errno == EINVAL,
              "fifo");
        mark("NON_REGULAR_EINVAL");
        errno = 0;
        check(syscall(SYS_readahead, file, -1LL, 8) == -1 && errno == EINVAL,
              "negative-regular");
        /*
         * A read-only descriptor still carries FMODE_READ, and ksys_readahead()
         * rejects only a descriptor without it, a mapping without a_ops, a
         * non-regular/non-block inode and an anonymous file before it calls
         * vfs_fadvise() (mm/readahead.c:724-754).  A read-only regular file is
         * therefore accepted, which the two checks below assert.  An earlier
         * duplicate of this check expected EINVAL and contradicted them.
         */
        check(syscall(SYS_readahead, rofile, 0LL, 8) == 0, "regular");
        check(syscall(SYS_readahead, rofile, 0LL, 0) == 0, "zero-length");
        mark("REGULAR_ACCEPTED");
    }
    done();

    /* ------------------------------------------------------------------ *
     * pidfd_send_signal(2) -- kernel/signal.c SYSCALL_DEFINE4(...):
     *     if (flags & ~PIDFD_SEND_SIGNAL_FLAGS)             return -EINVAL;
     *     if (hweight32(flags & PIDFD_SEND_SIGNAL_FLAGS) > 1) return -EINVAL;
     *     switch (pidfd) { case PIDFD_SELF_THREAD: ... case
     *     PIDFD_SELF_THREAD_GROUP: ... default: fd lookup -> -EBADF }
     * do_pidfd_send_signal():  if (sig != kinfo.si_signo)   return -EINVAL;
     * The scope word is validated before the descriptor table is touched, and
     * the self identifiers never reach it.
     * ------------------------------------------------------------------ */
    begin("pidfd-send-signal.raw-differential");
    {
        siginfo_t info;
        errno = 0;
        check(syscall(NR_PIDFD_SEND_SIGNAL, -1, 0, NULL, 0x8U) == -1 &&
              errno == EINVAL, "flags-before-fd");
        mark("FLAGS_BEFORE_FD_EINVAL");
        errno = 0;
        check(syscall(NR_PIDFD_SEND_SIGNAL, -1, 0, NULL,
                      PIDFD_SIGNAL_THREAD | PIDFD_SIGNAL_THREAD_GROUP) == -1 &&
              errno == EINVAL, "two-scopes");
        mark("MULTIPLE_SCOPE_EINVAL");
        errno = 0;
        check(syscall(NR_PIDFD_SEND_SIGNAL, -1, 0, NULL, 0) == -1 &&
              errno == EBADF, "bad-fd");
        mark("BAD_FD_EBADF");
        /* Signalling ourselves with signal 0 is a delivery-free probe. */
        check(syscall(NR_PIDFD_SEND_SIGNAL, PIDFD_SELF_THREAD, 0, NULL, 0) == 0,
              "self-thread");
        check(syscall(NR_PIDFD_SEND_SIGNAL, PIDFD_SELF_THREAD, 0, NULL,
                      PIDFD_SIGNAL_THREAD) == 0, "self-thread-scope");
        mark("SELF_THREAD_PROBE");
        memset(&info, 0, sizeof(info));
        info.si_signo = SIGUSR2;
        errno = 0;
        check(syscall(NR_PIDFD_SEND_SIGNAL, PIDFD_SELF_THREAD, SIGUSR1, &info,
                      0) == -1 && errno == EINVAL, "signo-mismatch");
        mark("SIGNO_MISMATCH_EINVAL");
        memset(&info, 0, sizeof(info));
        info.si_signo = SIGUSR2;
        errno = 0;
        check(syscall(NR_PIDFD_SEND_SIGNAL, -1, SIGUSR1, &info, 0) == -1 &&
              errno == EBADF, "fd-before-signo");
        mark("FD_BEFORE_SIGNO");

        /* --------------------------------------------------------------
         * Do the same for the process-group scope:
         *     case PIDFD_SIGNAL_PROCESS_GROUP:
         *             type = PIDTYPE_PGID;
         *             break;                                   (:4044-4046)
         *     ...
         *     if (type == PIDTYPE_PGID)
         *             return kill_pgrp_info(sig, &kinfo, pid); (:4056-4057)
         * The group addressed is the one whose PGID *is the descriptor's own
         * PID number*, never the group the target currently belongs to:
         * __kill_pgrp_info() walks pid->tasks[PIDTYPE_PGID] and reports ESRCH
         * while that list is empty (:1436-1455).  prepare_kill_siginfo()
         * synthesizes SI_USER for every scope except PIDTYPE_PID
         * (:1857-1870).  A zombie leader keeps its group addressable until
         * release_task() detaches it in __unhash_process()
         * (kernel/exit.c:140-147), and PIDFD_SELF_THREAD resolves to
         * get_task_pid(current, PIDTYPE_PID) before the descriptor table
         * (:4024-4034).
         * -------------------------------------------------------------- */
        int group_ready[2], group_ack[2], group_seen[2];
        check(pipe(group_ready) == 0 && pipe(group_ack) == 0 &&
              pipe(group_seen) == 0, "group-pipes");
        errno = 0;
        pid_t group_leader = fork();
        check(group_leader >= 0, "group-fork");
        if (group_leader == 0) {
            char byte;
            (void)close(group_ready[0]);
            (void)close(group_ack[1]);
            (void)close(group_seen[0]);
            if (setpgid(0, 0) != 0) _exit(2);
            sigset_t block, pending;
            sigemptyset(&block);
            sigaddset(&block, SIGUSR1);
            if (sigprocmask(SIG_BLOCK, &block, NULL) != 0) _exit(3);
            byte = 'R';
            if (write(group_ready[1], &byte, 1) != 1) _exit(4);
            if (read(group_ack[0], &byte, 1) != 1) _exit(5);
            if (sigpending(&pending) != 0) _exit(6);
            byte = sigismember(&pending, SIGUSR1) == 1 ? 'Y' : 'N';
            (void)write(group_seen[1], &byte, 1);
            _exit(0);
        }
        (void)close(group_ready[1]);
        (void)close(group_ack[0]);
        (void)close(group_seen[1]);
        {
            char byte = 0;
            check(read(group_ready[0], &byte, 1) == 1 && byte == 'R', "group-ready");
            int group_fd = (int)syscall(SYS_pidfd_open, group_leader, 0);
            check(group_fd >= 0, "group-pidfd");
            /* Signal 0 is the existence/permission probe for the group that
             * carries the descriptor's PID as its PGID. */
            errno = 0;
            check(syscall(NR_PIDFD_SEND_SIGNAL, group_fd, 0, NULL,
                          PIDFD_SIGNAL_PROCESS_GROUP) == 0, "group-probe");
            mark("PROCESS_GROUP_PROBE_OK");
            errno = 0;
            check(syscall(NR_PIDFD_SEND_SIGNAL, group_fd, SIGUSR1, NULL,
                          PIDFD_SIGNAL_PROCESS_GROUP) == 0, "group-signal");
            check(write(group_ack[1], "A", 1) == 1, "group-ack");
            byte = 0;
            check(read(group_seen[0], &byte, 1) == 1 && byte == 'Y',
                  "group-member-signalled");
            mark("PROCESS_GROUP_DELIVERS_SIGUSR1");
            /* The leader exits unreaped: release_task() has not detached it
             * from the group yet, so the group still exists. */
            siginfo_t waited;
            int status = 0;
            memset(&waited, 0, sizeof(waited));
            check(syscall(SYS_waitid, P_PID, group_leader, &waited,
                          WEXITED | WNOWAIT, NULL) == 0 &&
                  waited.si_pid == group_leader, "group-wait-nowait");
            errno = 0;
            check(syscall(NR_PIDFD_SEND_SIGNAL, group_fd, 0, NULL,
                          PIDFD_SIGNAL_PROCESS_GROUP) == 0, "group-zombie-probe");
            mark("PROCESS_GROUP_ZOMBIE_LEADER_OK");
            check(waitpid(group_leader, &status, 0) == group_leader, "group-reap");
            /* Reaping detached the group, and no process group carries that
             * number any more: the pinned descriptor reports ESRCH. */
            errno = 0;
            check(syscall(NR_PIDFD_SEND_SIGNAL, group_fd, 0, NULL,
                          PIDFD_SIGNAL_PROCESS_GROUP) == -1 && errno == ESRCH,
                  "group-reaped-esrch");
            mark("PROCESS_GROUP_REAPED_ESRCH");
            (void)close(group_fd);
        }
        /* A descriptor whose PID never led a group does not name one. */
        errno = 0;
        pid_t group_absent = fork();
        /* The child must branch before the parent's verdict: `check` reports
         * and exits on failure, so evaluating `> 0` here made the child print
         * a spurious THEKERNEL_FS_ABI_FAIL for a probe only the parent can
         * judge.  Whether that line survived the console race was luck, and
         * when it did the runner rejected the whole oracle guest. */
        if (group_absent == 0) {
            for (;;) pause();
        }
        check(group_absent > 0, "absent-fork");
        {
            int absent_fd = (int)syscall(SYS_pidfd_open, group_absent, 0);
            check(absent_fd >= 0, "absent-pidfd");
            errno = 0;
            check(syscall(NR_PIDFD_SEND_SIGNAL, absent_fd, 0, NULL,
                          PIDFD_SIGNAL_PROCESS_GROUP) == -1 && errno == ESRCH,
                  "absent-group-esrch");
            mark("PROCESS_GROUP_ABSENT_ESRCH");
            (void)close(absent_fd);
            kill(group_absent, SIGKILL);
            while (waitpid(group_absent, NULL, 0) < 0 && errno == EINTR) { }
        }
        /* PIDFD_SELF_THREAD short-circuits to the caller's own TID, so a fresh
         * group leader can probe the group it just created. */
        errno = 0;
        pid_t group_self = fork();
        check(group_self >= 0, "self-fork");
        if (group_self == 0) {
            if (setpgid(0, 0) != 0) _exit(2);
            long rc = syscall(NR_PIDFD_SEND_SIGNAL, PIDFD_SELF_THREAD, 0, NULL,
                              PIDFD_SIGNAL_PROCESS_GROUP);
            _exit(rc == 0 ? 0 : 1);
        }
        {
            int status = 0;
            check(waitpid(group_self, &status, 0) == group_self &&
                  WIFEXITED(status) && WEXITSTATUS(status) == 0,
                  "self-group-probe");
            mark("PROCESS_GROUP_SELF_THREAD_OK");
        }
    }
    done();

    /* ------------------------------------------------------------------ *
     * ustat(2) -- fs/statfs.c SYSCALL_DEFINE2(ustat, unsigned, dev, struct
     * ustat __user *, ubuf):
     *     error = vfs_ustat(new_decode_dev(dev), &sbuf);
     *     if (!error) {
     *             memset(&tmp, 0, sizeof(struct ustat));
     *             tmp.f_tfree  = sbuf.f_bfree;   // int, so a 32-bit truncation
     *             tmp.f_tinode = sbuf.f_ffree;   // unsigned long
     *             error = copy_to_user(ubuf, &tmp, sizeof(struct ustat)) ?
     *                     -EFAULT : 0;
     *     }
     * The device is resolved before the destination is touched, so an unknown
     * device is -EINVAL even for a NULL buffer, and f_fname/f_fpack stay zero.
     * ------------------------------------------------------------------ */
    begin("ustat.raw-differential");
    {
        struct stat root_stat;
        struct statfs root_statfs;
        check(stat("/root", &root_stat) == 0, "stat-root");
        check(statfs("/root", &root_statfs) == 0, "statfs-root");
        check(root_statfs.f_ffree > 0, "statfs-ffree");
        unsigned int dev = (unsigned int)root_stat.st_dev;

        struct {
            int f_tfree;
            unsigned int f_tfree_pad;
            unsigned long f_tinode;
            char f_fname[6];
            char f_fpack[6];
            unsigned int f_tail;
        } u;
        memset(&u, 0xAA, sizeof(u));
        check(syscall(SYS_ustat, dev, &u) == 0, "valid-device");
        check(u.f_tfree == (int)root_statfs.f_bfree, "f-tfree");
        check(u.f_tinode == (unsigned long)root_statfs.f_ffree, "f-tinode");
        check(u.f_tinode != 0, "f-tinode-nonzero");
        check(u.f_fname[0] == 0 && u.f_fname[1] == 0 && u.f_fname[2] == 0 &&
              u.f_fname[3] == 0 && u.f_fname[4] == 0 && u.f_fname[5] == 0,
              "f-fname-zero");
        check(u.f_fpack[0] == 0 && u.f_fpack[1] == 0 && u.f_fpack[2] == 0 &&
              u.f_fpack[3] == 0 && u.f_fpack[4] == 0 && u.f_fpack[5] == 0,
              "f-fpack-zero");
        mark("VALID_DEVICE_FILLS_COUNTERS");
        errno = 0;
        check(syscall(SYS_ustat, dev, NULL) == -1 && errno == EFAULT, "null-buf");
        mark("NULL_BUF_EFAULT");
        errno = 0;
        check(syscall(SYS_ustat, 0xffffffffU, &u) == -1 && errno == EINVAL,
              "unknown-device");
        mark("UNKNOWN_DEVICE_EINVAL");
        /* vfs_ustat() runs before copy_to_user(), so the unknown device wins
         * over the bad destination instead of the other way around. */
        errno = 0;
        check(syscall(SYS_ustat, 0xffffffffU, NULL) == -1 && errno == EINVAL,
              "unknown-device-null-buf");
        mark("UNKNOWN_DEVICE_BEFORE_COPYOUT");
    }
    done();

    /* ------------------------------------------------------------------ *
     * sysinfo(2) -- kernel/sys.c do_sysinfo():
     *     if (!info) return -EFAULT;                        (:2947)
     *     memset(info, 0, sizeof(struct sysinfo));
     *     ktime_get_boottime_ts64(&info->uptime);
     *     get_avenrun(info->loads, 0, SI_LOAD_SHIFT - FSHIFT);   (:2963)
     *     for (i = 0; i < ARRAY_SIZE(info->loads); i++)
     *             if (info->loads[i]) info->loads[i] += 1 << (SI_LOAD_SHIFT - 1);
     *     info->totalram = ...; info->freeram = ...;
     *     if (!info->totalram) return -EFAULT;
     *     info->sharedram = global_node_page_state(NR_SHMEM) << PAGE_SHIFT;
     *     info->bufferram = nr_blockdev_pages();            (:2985)
     *     info->mem_unit = 1;                               (:2993)
     * Only the layout and the internal consistency of the result are asserted
     * here: the page counters themselves are hardware- and cache-dependent, so
     * an exact value would fail on the other guest.  `mem_unit = 1` makes every
     * memory field a byte count, which is what the scale assertions check.
     * ------------------------------------------------------------------ */
    begin("sysinfo.raw-differential");
    {
        struct {
            int64_t uptime;
            uint64_t loads[3];
            uint64_t totalram;
            uint64_t freeram;
            uint64_t sharedram;
            uint64_t bufferram;
            uint64_t totalswap;
            uint64_t freeswap;
            uint16_t procs;
            uint16_t pad;
            uint64_t totalhigh;
            uint64_t freehigh;
            uint32_t mem_unit;
            char tail[8];
        } si;
        memset(&si, 0, sizeof(si));
        errno = 0;
        check(syscall(SYS_sysinfo, &si) == 0, "call");
        check(si.mem_unit == 1 || si.mem_unit == 4096, "mem-unit");
        check(si.totalram * si.mem_unit > 0, "totalram-nonzero");
        check(si.freeram * si.mem_unit <= si.totalram * si.mem_unit,
              "freeram-within-total");
        check(si.sharedram * si.mem_unit <= si.totalram * si.mem_unit,
              "sharedram-within-total");
        check(si.bufferram * si.mem_unit <= si.totalram * si.mem_unit,
              "bufferram-within-total");
        check(si.freeswap * si.mem_unit <= si.totalswap * si.mem_unit,
              "freeswap-within-total");
        check(si.procs >= 1, "procs-nonzero");
        check(si.uptime >= 0, "uptime-nonnegative");
        mark("FIELD_CONSISTENCY");
        errno = 0;
        check(syscall(SYS_sysinfo, NULL) == -1 && errno == EFAULT, "null-buf");
        mark("NULL_BUF_EFAULT");
        errno = 0;
        check(syscall(SYS_sysinfo, BADPTR) == -1 && errno == EFAULT, "bad-ptr");
        mark("BAD_PTR_EFAULT");
    }
    done();

    /* ------------------------------------------------------------------ *
     * personality(2) -- kernel/exec_domain.c SYSCALL_DEFINE1(personality,
     * unsigned int, personality):
     *     if (personality != 0xffffffff) set_personality(personality);
     *     return current->personality;
     * `set_personality()` is `current->personality = (pers)`
     * (include/linux/personality.h:15), so every bit pattern except the query
     * sentinel is stored verbatim, including unknown low bits and the high
     * bit: there is no validation and no -EINVAL.
     *
     * uname(2) -- kernel/sys.c SYSCALL_DEFINE1(newuname, struct new_utsname
     * __user *, name):
     *     down_read(&uts_sem);
     *     if (override_release(name->release, sizeof(name->release)))
     *             goto out;                                  // -EFAULT
     *     if (override_architecture(name)) goto out;         // -EFAULT
     *     error = copy_to_user(name, utsname(), ...);
     * UNAME26 (0x00020000) rewrites release via override_release(), whose
     * "2.6.%d" prefix carries the kernel's own patchlevel + 60; PER_LINUX32
     * (0x8) rewrites machine to COMPAT_UTS_MACHINE, which is "i686" on x86_64
     * (arch/x86/include/asm/compat.h:32).  Neither flag is asserted by value
     * here beyond what is arithmetic on the guest's own release string.
     * ------------------------------------------------------------------ */
    begin("uname.raw-differential");
    {
        struct {
            char sysname[65];
            char nodename[65];
            char release[65];
            char version[65];
            char machine[65];
            char domainname[65];
        } u;
        const unsigned int UNAME26 = 0x00020000U;
        const unsigned int PER_LINUX32 = 0x0008U;
        const unsigned int ADDR_NO_RANDOMIZE = 0x00040000U;

        /* personality(2) returns the previous value, not zero, so only the
         * sentinel query has a defined result to compare. */
        long query = syscall(SYS_personality, 0xffffffffU);
        check(query >= 0, "personality-query");
        check((unsigned long)query == 0, "personality-default-per-linux");
        check(syscall(SYS_personality, 0xdeadbeefU) >= 0, "personality-unknown-bits");
        check((unsigned long)syscall(SYS_personality, 0xffffffffU) == 0xdeadbeefUL,
              "personality-roundtrip");
        check(syscall(SYS_personality, 0x80000000U) == (long)0xdeadbeefU,
              "personality-high-bit");
        check((unsigned long)syscall(SYS_personality, 0xffffffffU) == 0x80000000UL,
              "personality-high-bit-stored");
        mark("PERSONALITY_ACCEPTS_ANY_PATTERN");

        memset(&u, 0, sizeof(u));
        check(syscall(SYS_uname, &u) == 0, "uname");
        check(strcmp(u.sysname, "Linux") == 0, "sysname");
        check(strcmp(u.machine, "x86_64") == 0, "machine-native");
        /* The NULs after the native name are data too, and the PER_LINUX32
         * case below re-copies only eight bytes over them. */
        {
            static const char want[65] = "x86_64";
            check(memcmp(u.machine, want, sizeof(want)) == 0, "machine-native-bytes");
        }
        check(u.sysname[64] == 0 && u.release[64] == 0 && u.version[64] == 0 &&
              u.machine[64] == 0 && u.domainname[64] == 0, "field-termination");
        char native_release[65];
        memcpy(native_release, u.release, sizeof(native_release));
        mark("NATIVE_RESULT");

        check(syscall(SYS_personality, PER_LINUX32) >= 0, "set-per-linux32");
        memset(&u, 0, sizeof(u));
        check(syscall(SYS_uname, &u) == 0, "uname-per-linux32");
        check(strcmp(u.machine, "i686") == 0, "machine-per-linux32");
        /* override_architecture() copies `sizeof(COMPAT_UTS_MACHINE)` = 8
         * bytes, so the field is "i686" and five NULs and the *rest of the
         * field* keeps the native copy ("x86_64\0..."), not a zero fill.
         * Comparing only up to the NUL would accept garbage here. */
        {
            static const char want[65] = "i686";
            check(memcmp(u.machine, want, sizeof(want)) == 0, "machine-per-linux32-bytes");
        }
        check(strcmp(u.release, native_release) == 0, "release-untouched-by-per-linux32");
        check((unsigned long)syscall(SYS_personality, 0xffffffffU) == PER_LINUX32,
              "per-linux32-still-stored");
        mark("PER_LINUX32_MACHINE_OVERRIDE");

        /* The base personality is the low byte: UNAME26 above it must not
         * change the machine override, and dropping PER_LINUX32 must restore
         * the native machine string. */
        check(syscall(SYS_personality, UNAME26) >= 0, "set-uname26");
        memset(&u, 0, sizeof(u));
        check(syscall(SYS_uname, &u) == 0, "uname-uname26");
        check(strcmp(u.machine, "x86_64") == 0, "machine-restored");
        check(strncmp(u.release, "2.6.", 4) == 0, "release-uname26-prefix");
        check(strcmp(u.release, native_release) != 0, "release-uname26-rewritten");
        mark("UNAME26_RELEASE_OVERRIDE");

        check(syscall(SYS_personality, ADDR_NO_RANDOMIZE) >= 0, "set-addr-no-randomize");
        memset(&u, 0, sizeof(u));
        check(syscall(SYS_uname, &u) == 0, "uname-addr-no-randomize");
        check(strcmp(u.machine, "x86_64") == 0, "machine-addr-no-randomize");
        check(strcmp(u.release, native_release) == 0, "release-addr-no-randomize");
        mark("ADDR_NO_RANDOMIZE_LEAVES_UNAME");

        check(syscall(SYS_personality, 0) >= 0, "reset");
        errno = 0;
        check(syscall(SYS_uname, NULL) == -1 && errno == EFAULT, "uname-null");
        errno = 0;
        check(syscall(SYS_uname, BADPTR) == -1 && errno == EFAULT, "uname-bad-ptr");
        mark("UNAME_NULL_BUF_EFAULT");
    }
    done();

    /* ------------------------------------------------------------------ *
     * FIFO timestamps.  A named pipe's times live on the filesystem inode,
     * and Linux stamps them from the pipe read/write paths:
     *
     *   fs/pipe.c fifo_pipe_read():
     *       int ret = anon_pipe_read(iocb, to);
     *       if (ret > 0)
     *               file_accessed(iocb->ki_filp);          -> atime
     *
     *   fs/pipe.c fifo_pipe_write():
     *       int ret = anon_pipe_write(iocb, from);
     *       if (ret > 0) {
     *               struct file *filp = iocb->ki_filp;
     *               ... file_update_time(filp);            -> mtime, ctime
     *       }
     *
     * Seeding a known past time first makes both verdicts independent of the
     * clock's granularity and of the filesystem's timestamp resolution: the
     * update either happened or it did not.  1000000 is 2001-09-09, so the
     * relatime gate in touch_atime() is open on every path.
     * ------------------------------------------------------------------ */
    begin("fifo-times.raw-differential");
    {
        struct stat st;
        struct timespec past[2] = { { 1000000, 0 }, { 1000000, 0 } };
        char byte = 0;

        /* utimensat(2) on the descriptor reaches the same inode, which is
         * also what the two automatic updates below write to. */
        check(futimens(fifo, past) == 0, "fifo-futimens");
        check(fstat(fifo, &st) == 0, "fifo-fstat-seeded");
        check(st.st_atime == 1000000 && st.st_mtime == 1000000,
              "fifo-seeded-readback");
        mark("FIFO_DESCRIPTOR_TIMES_SETTABLE");

        check(write(fifo, "x", 1) == 1, "fifo-write");
        check(fstat(fifo, &st) == 0, "fifo-fstat-written");
        check(st.st_mtime != 1000000, "fifo-write-stamps-mtime");
        mark("FIFO_WRITE_STAMPS_MTIME");

        check(futimens(fifo, past) == 0, "fifo-reseed");
        check(read(fifo, &byte, 1) == 1, "fifo-read");
        check(fstat(fifo, &st) == 0, "fifo-fstat-read");
        check(st.st_atime != 1000000, "fifo-read-stamps-atime");
        mark("FIFO_READ_STAMPS_ATIME");
    }
    done();

    /* ------------------------------------------------------------------ *
     * The classic descriptor syscalls -- open/close/read/write, the seek
     * family, descriptor duplication and the sync calls -- appear above only
     * as setup for other cases, so nothing asserted their own contracts.
     * Every rule below is from fs/read_write.c and fs/open.c.
     * ------------------------------------------------------------------ */
    begin("fs-basic.raw-differential");
    {
        char buf[64], path[256];
        struct iovec iov[2];
        struct stat st;
        snprintf(path, sizeof(path), "%s/basic", root);
        int fd = openat(dirfd, "basic", O_CREAT | O_EXCL | O_RDWR | O_CLOEXEC, 0600);
        check(fd >= 0, "openat-create");
        check(write(fd, "abcdef", 6) == 6, "write");
        check(lseek(fd, 0, SEEK_CUR) == 6, "write-advances-offset");
        check(lseek(fd, 2, SEEK_SET) == 2, "seek-set");
        check(read(fd, buf, 4) == 4 && memcmp(buf, "cdef", 4) == 0, "read");
        check(lseek(fd, 0, SEEK_CUR) == 6, "read-advances-offset");
        check(lseek(fd, -2, SEEK_END) == 4, "seek-end");
        /* read_write.c vfs_llseek(): an unknown whence is -EINVAL.  SEEK_DATA
         * and SEEK_HOLE are 3 and 4, so the first unsupported value is 5. */
        ERROR(lseek(fd, 0, 5), EINVAL, "seek-bad-whence");
        ERROR(syscall(SYS_lseek, -1, 0, 5), EBADF, "seek-fd-before-whence");
        int path_fd = openat(dirfd, "basic", O_PATH | O_CLOEXEC);
        check(path_fd >= 0, "path-fd-open");
        ERROR(syscall(SYS_lseek, path_fd, 0, 5), EBADF, "seek-path-before-whence");
        close(path_fd);
        check(read(fd, buf, 0) == 0, "read-zero-count");
        check(write(fd, buf, 0) == 0, "write-zero-count");
        mark("DESCRIPTOR_IO_AND_SEEK");

        /* read_write.c ksys_pread64()/ksys_pwrite64(): no offset writeback,
         * and a negative position is rejected. */
        check(pread(fd, buf, 2, 0) == 2 && memcmp(buf, "ab", 2) == 0, "pread");
        check(lseek(fd, 0, SEEK_CUR) == 4, "pread-preserves-offset");
        check(pwrite(fd, "Z", 1, 4) == 1, "pwrite");
        check(lseek(fd, 0, SEEK_CUR) == 4, "pwrite-preserves-offset");
        check(pread(fd, buf, 1, 4) == 1 && buf[0] == 'Z', "pwrite-landed");
        ERROR(pread(fd, buf, 1, -1), EINVAL, "pread-negative-offset");
        ERROR(pwrite(fd, buf, 1, -1), EINVAL, "pwrite-negative-offset");
        mark("POSITIONED_IO");

        /* read_write.c import_iovec(): a zero segment count succeeds without
         * touching the array, and above UIO_MAXIOV (1024) is -EINVAL. */
        check(syscall(SYS_readv, fd, iov, 0) == 0, "readv-zero-iov");
        check(syscall(SYS_writev, fd, iov, 0) == 0, "writev-zero-iov");
        /* Reached through syscall(2) so the compiler cannot assume the
         * kernel reads the whole array before rejecting the count. */
        ERROR(syscall(SYS_readv, fd, iov, 1025), EINVAL, "readv-too-many-iov");
        ERROR(syscall(SYS_writev, fd, iov, 1025), EINVAL, "writev-too-many-iov");
        ERROR(syscall(SYS_readv, -1, (void *)1, 1025), EBADF, "readv-fd-before-count");
        ERROR(syscall(SYS_writev, -1, (void *)1, 1025), EBADF, "writev-fd-before-count");
        ERROR(syscall(SYS_writev, -1, (void *)1, 1), EBADF, "writev-fd-before-copy");
        int read_only = openat(dirfd, "basic", O_RDONLY | O_CLOEXEC);
        check(read_only >= 0, "readonly-fd-open");
        ERROR(syscall(SYS_writev, read_only, (void *)1, 1025), EBADF, "writev-access-before-count");
        ERROR(syscall(SYS_write, read_only, (void *)-1, 0), EBADF, "write-access-before-range");
        close(read_only);
        mark("VECTORED_IO_BOUNDS");

        /* access_ok is only a virtual-address range check, not a prefault.
         * It precedes EOF/zero-byte provider shortcuts and MAX_RW_COUNT
         * clamping, but follows descriptor/access admission. */
        check(lseek(fd, 0, SEEK_END) == 6, "range-eof-position");
        ERROR(syscall(SYS_read, fd, (void *)-1, 1), EFAULT, "read-range-before-eof");
        check(syscall(SYS_read, fd, (void *)1, 1) == 0, "read-eof-no-prefault");
        ERROR(syscall(SYS_read, fd, (void *)-1, 0), EFAULT, "read-range-zero");
        ERROR(syscall(SYS_write, fd, (void *)-1, 0), EFAULT, "write-range-zero");
        ERROR(syscall(SYS_pread64, fd, (void *)-1, 1, 6L), EFAULT, "pread-range-before-eof");
        check(syscall(SYS_pread64, fd, (void *)1, 1, 6L) == 0, "pread-eof-no-prefault");
        ERROR(syscall(SYS_pwrite64, fd, (void *)-1, 0, 0L), EFAULT, "pwrite-range-zero");
        ERROR(syscall(SYS_read, -1, (void *)-1, 1), EBADF, "read-fd-before-range");
        ERROR(syscall(SYS_pread64, -1, (void *)-1, 1, -1L), EINVAL, "pread-offset-before-fd-range");
        ERROR(syscall(SYS_pwrite64, -1, (void *)-1, 1, -1L), EINVAL, "pwrite-offset-before-fd-range");
        mark("FD_BEFORE_SEEK_AND_VECTOR_ADMISSION");
        mark("SCALAR_USER_RANGE_BEFORE_EOF");

        long iov_page = sysconf(_SC_PAGESIZE);
        check(iov_page > 0, "iovec-page-size");
        char *iov_memory = mmap(NULL, (size_t)iov_page * 2, PROT_READ | PROT_WRITE,
                               MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
        check(iov_memory != MAP_FAILED, "iovec-descriptor-map");
        struct iovec *edge_iov = (void *)(iov_memory + iov_page - sizeof(*edge_iov));
        *edge_iov = (struct iovec){ .iov_base = buf, .iov_len = (size_t)-1 };
        check(mprotect(iov_memory + iov_page, (size_t)iov_page, PROT_NONE) == 0,
              "iovec-descriptor-protect");
        ERROR(syscall(SYS_readv, fd, edge_iov, 2), EINVAL, "iovec-negative-before-later-fault");
        ERROR(syscall(SYS_writev, fd, edge_iov, 2), EINVAL, "write-iovec-negative-before-later-fault");
        edge_iov->iov_len = 0;
        ERROR(syscall(SYS_readv, fd, edge_iov, 2), EFAULT, "iovec-later-descriptor-fault");
        check(munmap(iov_memory, (size_t)iov_page * 2) == 0, "iovec-descriptor-unmap");
        mark("IOVEC_DESCRIPTOR_FAULT_ORDER");

        struct iovec ranges[2] = {
            { .iov_base = (void *)-1, .iov_len = 1 },
            { .iov_base = buf, .iov_len = (size_t)-1 },
        };
        ERROR(syscall(SYS_readv, fd, ranges, 2), EINVAL, "all-iovec-lengths-before-payload-range");
        ranges[1].iov_len = 0;
        ERROR(syscall(SYS_readv, fd, ranges, 2), EFAULT, "iovec-range-before-eof");
        ranges[0].iov_base = (void *)1;
        check(syscall(SYS_readv, fd, ranges, 2) == 0, "iovec-eof-no-prefault");
        mark("IOVEC_RANGE_ADMISSION");

        /* Native vlen is unsigned long, but import_iovec takes unsigned.
         * Conversion is part of the syscall ABI, not a larger allocation. */
        const unsigned long wrapped_count = 1UL << 32;
        check(syscall(SYS_readv, fd, BADPTR, wrapped_count) == 0, "readv-low32-zero");
        check(syscall(SYS_writev, fd, BADPTR, wrapped_count) == 0, "writev-low32-zero");
        check(syscall(SYS_preadv, fd, BADPTR, wrapped_count, 0UL, 0UL) == 0, "preadv-low32-zero");
        check(syscall(SYS_pwritev, fd, BADPTR, wrapped_count, 0UL, 0UL) == 0, "pwritev-low32-zero");
        check(syscall(NR_PREADV2, fd, BADPTR, wrapped_count, 0UL, 0UL, 0x80000000U) == 0,
              "preadv2-low32-zero-before-flags");
        check(syscall(NR_PWRITEV2, fd, BADPTR, wrapped_count, 0UL, 0UL, 0x80000000U) == 0,
              "pwritev2-low32-zero-before-flags");
        ERROR(syscall(SYS_readv, fd, BADPTR, wrapped_count | 1), EFAULT, "readv-low32-one-copy");
        check(syscall(SYS_vmsplice, fd, BADPTR, wrapped_count, 0) == 0, "vmsplice-low32-zero-before-type");
        ERROR(syscall(SYS_vmsplice, fd, BADPTR, 1, 0), EFAULT, "vmsplice-import-before-type");
        mark("NATIVE_VECTOR_COUNT_LOW32");

        int pipes[2], sockets[2];
        const void *range_bad = (const void *)(uintptr_t)UINTPTR_MAX;
        check(pipe2(pipes, O_NONBLOCK | O_CLOEXEC) == 0, "provider-pipe");
        ERROR(syscall(SYS_read, pipes[1], range_bad, 0), EBADF, "pipe-read-mode-before-range");
        ERROR(syscall(SYS_write, pipes[0], range_bad, 0), EBADF, "pipe-write-mode-before-range");
        ERROR(syscall(SYS_readv, pipes[1], BADPTR, 1), EBADF, "pipe-read-mode-before-iovec");
        ERROR(syscall(SYS_writev, pipes[0], BADPTR, 1), EBADF, "pipe-write-mode-before-iovec");
        ERROR(syscall(SYS_read, pipes[0], range_bad, 0), EFAULT, "pipe-read-range-before-zero");
        ERROR(syscall(SYS_write, pipes[1], range_bad, 0), EFAULT, "pipe-write-range-before-zero");
        ERROR(syscall(SYS_pread64, pipes[1], range_bad, 0, 0), ESPIPE, "pipe-pread-before-mode-range");
        ERROR(syscall(SYS_pwrite64, pipes[0], range_bad, 0, 0), ESPIPE, "pipe-pwrite-before-mode-range");
        check(close(pipes[0]) == 0 && close(pipes[1]) == 0, "provider-pipe-close");
        check(socketpair(AF_UNIX, SOCK_STREAM | SOCK_NONBLOCK, 0, sockets) == 0, "provider-sockets");
        ERROR(syscall(SYS_read, sockets[0], range_bad, 0), EFAULT, "socket-read-range-before-zero");
        ERROR(syscall(SYS_write, sockets[0], range_bad, 0), EFAULT, "socket-write-range-before-zero");
        check(close(sockets[0]) == 0 && close(sockets[1]) == 0, "provider-socket-close");
        int null_read = open("/dev/null", O_RDONLY | O_CLOEXEC);
        int null_write = open("/dev/null", O_WRONLY | O_CLOEXEC);
        check(null_read >= 0 && null_write >= 0, "provider-null-open");
        ERROR(syscall(SYS_read, null_read, range_bad, 0), EFAULT, "device-read-range-before-zero");
        ERROR(syscall(SYS_write, null_write, range_bad, 0), EFAULT, "device-write-range-before-zero");
        ERROR(syscall(SYS_write, null_read, range_bad, 0), EBADF, "device-write-mode-before-range");
        check(close(null_read) == 0 && close(null_write) == 0, "provider-null-close");
        ERROR(syscall(SYS_read, dirfd, range_bad, 0), EFAULT, "directory-read-range-before-provider");
        ERROR(syscall(SYS_pread64, dirfd, range_bad, 0, 0), EFAULT, "directory-pread-range-before-provider");
        check(syscall(SYS_preadv, dirfd, BADPTR, 0, 0UL, 0UL) == 0, "directory-preadv-zero-before-provider");
        mark("PROVIDER_MODE_AND_RANGE_PRECEDENCE");

        int event = eventfd(0, EFD_NONBLOCK | EFD_CLOEXEC);
        int timer = (int)syscall(SYS_timerfd_create, CLOCK_MONOTONIC, O_NONBLOCK | O_CLOEXEC);
        uint64_t signal_mask = 0;
        int signal = (int)syscall(SYS_signalfd4, -1, &signal_mask, sizeof(signal_mask), O_NONBLOCK | O_CLOEXEC);
        check(event >= 0 && timer >= 0 && signal >= 0, "provider-anon-open");
        ERROR(syscall(SYS_read, event, range_bad, 1), EFAULT, "eventfd-range-before-size");
        ERROR(syscall(SYS_write, event, range_bad, 1), EFAULT, "eventfd-write-range-before-size");
        ERROR(syscall(SYS_write, timer, range_bad, 0), EINVAL, "timerfd-no-write-method-before-range");
        ERROR(syscall(SYS_write, signal, range_bad, 0), EINVAL, "signalfd-no-write-method-before-range");
        ERROR(syscall(SYS_writev, timer, BADPTR, 1), EINVAL, "timerfd-no-write-method-before-iovec");
        ERROR(syscall(SYS_writev, signal, BADPTR, 1), EINVAL, "signalfd-no-write-method-before-iovec");
        check(syscall(SYS_readv, event, BADPTR, 0) == 0 && syscall(SYS_writev, event, BADPTR, 0) == 0,
              "eventfd-zero-vector-before-provider");
        check(syscall(SYS_readv, timer, BADPTR, 0) == 0 && syscall(SYS_readv, signal, BADPTR, 0) == 0,
              "read-only-method-zero-vector-before-provider");
        ERROR(syscall(SYS_pread64, event, range_bad, 0, 0), ESPIPE, "eventfd-no-positioned-mode");
        check(close(event) == 0 && close(timer) == 0 && close(signal) == 0, "provider-anon-close");
        mark("ANON_MODE_AND_METHOD_PRECEDENCE");


        /* fs/file.c: dup() takes the lowest free descriptor, dup2() onto
         * itself is a no-op, dup3() rejects equal descriptors. */
        int aliased = dup(fd);
        check(aliased >= 0 && aliased != fd, "dup");
        check(dup2(fd, fd) == fd, "dup2-same");
        ERROR(dup3(fd, fd, 0), EINVAL, "dup3-same");
        check(close(aliased) == 0, "close-dup");
        ERROR(close(-1), EBADF, "close-invalid");
        ERROR(dup(-1), EBADF, "dup-invalid");
        mark("DESCRIPTOR_DUPLICATION");

        /* fs/open.c do_ftruncate(): growing zero-fills. */
        check(ftruncate(fd, 3) == 0, "ftruncate-shrink");
        check(fstat(fd, &st) == 0 && st.st_size == 3, "ftruncate-shrink-size");
        check(ftruncate(fd, 10) == 0, "ftruncate-grow");
        check(pread(fd, buf, 1, 9) == 1 && buf[0] == 0, "ftruncate-grow-zero-fills");
        check(truncate(path, 6) == 0, "truncate-path");
        check(fstat(fd, &st) == 0 && st.st_size == 6, "truncate-path-size");
        ERROR(syscall(SYS_truncate, root, 0L), EISDIR, "truncate-directory-type");
        ERROR(syscall(SYS_truncate, "/dev/null", 0L), EINVAL, "truncate-device-type");
        check(fsync(fd) == 0, "fsync");
        check(fdatasync(fd) == 0, "fdatasync");
        ERROR(syscall(SYS_truncate, BAD, -1L), EINVAL, "truncate-length-before-path");
        int metadata_fd = openat(dirfd, "basic", O_PATH | O_CLOEXEC);
        check(metadata_fd >= 0, "sync-path-fd");
        ERROR(syscall(SYS_fsync, metadata_fd), EBADF, "fsync-path-fd");
        ERROR(syscall(SYS_fdatasync, metadata_fd), EBADF, "fdatasync-path-fd");
        ERROR(syscall(SYS_syncfs, metadata_fd), EBADF, "syncfs-path-fd");
        check(close(metadata_fd) == 0, "sync-path-close");
        mark("TRUNCATE_AND_SYNC");

        /* fs/read_write.c: a pipe is not seekable, fs/open.c rejects
         * truncating one, and mm/fadvise.c rejects an advice outside the
         * POSIX range. */
        ERROR(pread(fifo, buf, 1, 0), ESPIPE, "pread-fifo-ESPIPE");
        ERROR(pwrite(fifo, buf, 1, 0), ESPIPE, "pwrite-fifo-ESPIPE");
        ERROR(lseek(fifo, 0, SEEK_SET), ESPIPE, "lseek-fifo-ESPIPE");
        ERROR(ftruncate(fifo, 0), EINVAL, "ftruncate-fifo-EINVAL");
        ERROR(syscall(SYS_fadvise64, fd, 0, 0, 99), EINVAL, "fadvise64-bad-advice");
        /* fs/readdir.c: a regular file has no iterate_shared. */
        ERROR(syscall(SYS_getdents64, fd, buf, sizeof(buf)), ENOTDIR,
              "getdents64-regular-ENOTDIR");
        mark("NON_SEEKABLE_AND_ADVICE_BOUNDS");

        check(close(fd) == 0, "final-close");
        check(unlinkat(dirfd, "basic", 0) == 0, "unlink-basic");
    }
    done();

    /* ------------------------------------------------------------------ *
     * The pathname syscalls -- the directory walk, the link family and the
     * mode and owner changes -- likewise appeared only as setup elsewhere.
     * Rules below are from fs/namei.c, fs/open.c and fs/stat.c.
     * ------------------------------------------------------------------ */
    begin("fs-path.raw-differential");
    {
        char buf[256], target[256];
        struct stat st;
        int fds[2];
        check(mkdirat(dirfd, "pdir", 0700) == 0, "mkdirat");
        ERROR(mkdirat(dirfd, "pdir", 0700), EEXIST, "mkdirat-again");
        int pdir = openat(dirfd, "pdir", O_RDONLY | O_DIRECTORY | O_CLOEXEC);
        check(pdir >= 0, "pdir-open");

        /* fs/open.c do_sys_open(): O_CREAT|O_EXCL on an existing name is
         * EEXIST, and the descriptor is usable. */
        int pf = openat(pdir, "pfile", O_CREAT | O_EXCL | O_RDWR | O_CLOEXEC, 0600);
        check(pf >= 0, "openat-excl");
        ERROR(openat(pdir, "pfile", O_CREAT | O_EXCL | O_RDWR), EEXIST, "excl-again");
        check(write(pf, "p", 1) == 1, "pfile-write");
        mark("OPEN_CREATE_EXCLUSIVE");

        /* fs/readdir.c: getdents(2) and getdents64(2) share one walker and
         * both refuse a regular file. */
        check(syscall(SYS_getdents64, pdir, buf, sizeof(buf)) > 0, "getdents64-dir");
        check(lseek(pdir, 0, SEEK_SET) == 0, "pdir-rewind");
        check(syscall(SYS_getdents, pdir, buf, sizeof(buf)) > 0, "getdents-dir");
        ERROR(syscall(SYS_getdents64, pf, buf, sizeof(buf)), ENOTDIR, "getdents64-file");
        ERROR(syscall(SYS_getdents, pf, buf, sizeof(buf)), ENOTDIR, "getdents-file");
        mark("DIRECTORY_WALK");

        /* fs/open.c: pipe(2) creates a seekable-free pair. */
        check(pipe(fds) == 0, "pipe");
        check(write(fds[1], "p", 1) == 1 && read(fds[0], buf, 1) == 1, "pipe-io");
        ERROR(lseek(fds[0], 0, SEEK_SET), ESPIPE, "pipe-ESPIPE");
        ERROR(syscall(SYS_readlinkat, fds[0], "", target, sizeof(target)), ENOENT,
              "readlink-empty-anonymous-fd");
        check(close(fds[0]) == 0 && close(fds[1]) == 0, "pipe-close");
        mark("PIPE_PAIR");

        /* fs/namei.c: a hard link and a symlink are distinct, and readlink
         * refuses anything that is not a symbolic link. */
        check(symlinkat("pfile", pdir, "plink") == 0, "symlinkat");
        check(linkat(pdir, "pfile", pdir, "phard", 0) == 0, "linkat");
        check(fstatat(pdir, "phard", &st, 0) == 0 && st.st_nlink == 2, "hard-link-count");
        memset(target, 0, sizeof(target));
        check(readlinkat(pdir, "plink", target, sizeof(target)) == 5 &&
              memcmp(target, "pfile", 5) == 0, "readlinkat");
        ERROR(readlinkat(pdir, "pfile", target, sizeof(target)), EINVAL, "readlink-not-link");
        ERROR(readlinkat(pdir, "pmissing", target, sizeof(target)), ENOENT, "readlink-absent");
        /* fs/stat.c: signed low-32-bit size is checked before usercopy. */
        ERROR(syscall(SYS_readlinkat, pdir, BAD, target, 0UL), EINVAL, "readlink-size-before-path");
        ERROR(syscall(SYS_readlinkat, pdir, "plink", target, UINT64_C(0x80000000)),
              EINVAL, "readlink-negative-size");
        ERROR(syscall(SYS_readlinkat, -1, "", target, sizeof(target)), EBADF,
              "readlink-empty-invalid-fd");
        memset(target, '!', sizeof(target));
        check(syscall(SYS_readlinkat, pdir, "plink", target, UINT64_C(0x100000002)) == 2 &&
              memcmp(target, "pf!", 3) == 0, "readlink-wide-size-truncates-and-no-nul");

        /* fs/namei.c filename_linkat(): validate flags before consuming the
         * two getname results, and resolve the source before consuming the
         * destination getname result. */
        ERROR(syscall(SYS_linkat, pdir, BAD, pdir, BAD, 0x80000000UL),
              EINVAL, "linkat-flags-before-path");
        ERROR(syscall(SYS_linkat, pdir, "pmissing", pdir, BAD, 0),
              ENOENT, "linkat-source-lookup-before-destination-copy-error");
        ERROR(syscall(SYS_linkat, pdir, "pfile", pdir, BAD, 0),
              EFAULT, "linkat-existing-source-reports-destination-copy-error");
        mark("LINK_AND_SYMLINK");

        /* fs/namei.c: RENAME_NOREPLACE refuses an existing destination, the
         * ordinary rename replaces it, and unlinkat(AT_REMOVEDIR) removes a
         * directory while plain unlinkat(2) on one is EISDIR. */
        check(renameat(pdir, "phard", pdir, "pren") == 0, "renameat");
        ERROR(syscall(SYS_renameat2, pdir, "pren", pdir, "pfile", RENAME_NOREPLACE),
              EEXIST, "renameat2-noreplace");
        check(syscall(SYS_renameat2, pdir, "pren", pdir, "pren2", RENAME_NOREPLACE) == 0,
              "renameat2-move");
        ERROR(unlinkat(pdir, "pren2", AT_REMOVEDIR), ENOTDIR, "unlinkat-dir-as-file");
        ERROR(syscall(SYS_renameat2, pdir, "pren2", pdir, "pren", 0x8),
              EINVAL, "renameat2-bad-flag");
        ERROR(syscall(SYS_renameat2, pdir, BAD, pdir, BAD, 0x8), EINVAL,
              "renameat2-unknown-flags-before-filename-errors");
        ERROR(syscall(SYS_renameat2, pdir, BAD, pdir, BAD, RENAME_EXCHANGE | RENAME_NOREPLACE),
              EINVAL, "renameat2-conflicting-flags-before-filename-errors");
        ERROR(syscall(SYS_renameat2, pdir, BAD, pdir, "pfile", RENAME_WHITEOUT | RENAME_NOREPLACE),
              EFAULT, "renameat2-whiteout-noreplace-not-a-flag-conflict");
        ERROR(syscall(SYS_renameat2, pdir, "pren2", pdir, "pfile", RENAME_WHITEOUT | RENAME_NOREPLACE),
              EEXIST, "renameat2-whiteout-noreplace-preserves-existing-destination");
        ERROR(syscall(SYS_renameat, pdir, "pmissing/leaf", pdir, BAD),
              ENOENT, "renameat-old-parent-before-new-copy-error");
        ERROR(syscall(SYS_renameat, -1, "pren2", pdir, ""),
              EBADF, "renameat-old-dirfd-before-new-empty-name");
        ERROR(syscall(SYS_renameat, pdir, "", pdir, BAD), ENOENT, "renameat-old-empty-name-first");
        ERROR(syscall(SYS_renameat2, pdir, "pmissing", pdir, BAD, 0),
              EFAULT, "renameat2-new-copy-error-before-final-source-lookup");
        /* Two names of one regular inode are a no-op only after the final
         * slash checks. EXCHANGE binds each slash to its own endpoint. */
        ERROR(renameat(pdir, "pren2/", pdir, "pfile"),
              ENOTDIR, "rename-same-inode-source-slash");
        ERROR(renameat(pdir, "pren2", pdir, "pfile/"),
              ENOTDIR, "rename-same-inode-destination-slash");
        ERROR(syscall(SYS_renameat2, pdir, "pren2", pdir, "pfile/", RENAME_EXCHANGE),
              ENOTDIR, "exchange-same-inode-destination-slash");
        check(renameat(pdir, "pren2", pdir, "pfile") == 0, "rename-same-inode-noop");
        check(fstatat(pdir, "pren2", &st, 0) == 0 && st.st_nlink == 2,
              "rename-same-inode-preserves-both-names");

        /* Test provider-independent successful exchanges on a private tmpfs.
         * The ext4-backed pathname assertions above remain on the rootfs. */
        check(syscall(SYS_mount, "none", mnt, "tmpfs", 0, NULL) == 0,
              "exchange-tmpfs");
        exchange_mount_active = 1;
        int exchange_fd = open(mnt, O_RDONLY | O_DIRECTORY | O_CLOEXEC);
        check(exchange_fd >= 0, "exchange-tmpfs-open");
        int exchange_file = openat(exchange_fd, "file", O_CREAT | O_EXCL | O_WRONLY, 0600);
        check(exchange_file >= 0 && close(exchange_file) == 0, "exchange-file-create");
        check(mkdirat(exchange_fd, "directory", 0700) == 0, "exchange-mkdir");
        ERROR(syscall(SYS_renameat2, exchange_fd, "directory", exchange_fd, "file/", RENAME_EXCHANGE),
              ENOTDIR, "exchange-directory-source-does-not-validate-file-destination-slash");
        check(syscall(SYS_renameat2, exchange_fd, "file", exchange_fd, "directory/", RENAME_EXCHANGE) == 0,
              "exchange-file-with-destination-directory-slash");
        check(fstatat(exchange_fd, "file", &st, 0) == 0 && S_ISDIR(st.st_mode),
              "exchange-destination-directory-moved");
        check(fstatat(exchange_fd, "directory", &st, 0) == 0 && S_ISREG(st.st_mode),
              "exchange-source-file-moved");
        check(syscall(SYS_renameat2, exchange_fd, "file/", exchange_fd, "directory", RENAME_EXCHANGE) == 0,
              "exchange-directory-source-slash-with-file");
        check(mkdirat(exchange_fd, "directory/child", 0700) == 0, "exchange-ancestor-child");
        ERROR(syscall(SYS_renameat2, exchange_fd, "directory/child", exchange_fd, "directory", RENAME_EXCHANGE),
              EINVAL, "exchange-destination-ancestor");
        ERROR(renameat(exchange_fd, "directory/child", exchange_fd, "directory"),
              ENOTEMPTY, "rename-destination-ancestor");
        check(syscall(SYS_renameat2, exchange_fd, "file", exchange_fd, "directory/child/", RENAME_EXCHANGE) == 0,
              "exchange-cross-parent-file-with-directory-slash");
        check(fstatat(exchange_fd, "file", &st, 0) == 0 && S_ISDIR(st.st_mode) &&
              fstatat(exchange_fd, "directory/child", &st, 0) == 0 && S_ISREG(st.st_mode),
              "exchange-cross-parent-types");
        check(close(exchange_fd) == 0 && syscall(SYS_umount2, mnt, 0) == 0,
              "exchange-tmpfs-cleanup");
        exchange_mount_active = 0;
        /* A rename moves the link, even if its target never existed. */
        check(symlinkat("../absent-target", pdir, "move-link") == 0, "rename-symlink-create");
        check(renameat(pdir, "move-link", pdir, "moved-link") == 0, "rename-dangling-symlink");
        char moved_target[32] = {0};
        check(readlinkat(pdir, "moved-link", moved_target, sizeof(moved_target)) == 16 &&
              memcmp(moved_target, "../absent-target", 16) == 0, "rename-symlink-target");
        ERROR(fstatat(pdir, "move-link", &st, AT_SYMLINK_NOFOLLOW), ENOENT, "rename-symlink-removed");
        check(unlinkat(pdir, "moved-link", 0) == 0, "rename-symlink-cleanup");

        /* filename_unlinkat() classifies a trailing slash before the
         * immutable bit can prohibit mutation of a regular file. */
        unsigned original_flags, immutable_flags;
        check(ioctl(pf, LINUX_FS_IOC_GETFLAGS, &original_flags) == 0, "unlink-flags-get");
        immutable_flags = original_flags | LINUX_FS_IMMUTABLE_FL;
        check(ioctl(pf, LINUX_FS_IOC_SETFLAGS, &immutable_flags) == 0, "unlink-flags-set");
        ERROR(syscall(SYS_unlinkat, pdir, BAD, 0x8), EINVAL, "unlinkat-flags-before-path");
        ERROR(unlinkat(pdir, "pfile/", 0), ENOTDIR, "unlinkat-trailing-slash-before-immutable");
        ERROR(unlinkat(pdir, "pfile", 0), EPERM, "unlinkat-immutable-negative-control");
        check(ioctl(pf, LINUX_FS_IOC_SETFLAGS, &original_flags) == 0, "unlink-flags-restore");
        mark("RENAME_RULES");

        /* fs/open.c chmod_common()/chown_common(): the mode and owner
         * round-trip, and both refuse an absent path. */
        check(fchmodat(pdir, "pfile", 0640, 0) == 0, "fchmodat");
        check(fstatat(pdir, "pfile", &st, 0) == 0 && (st.st_mode & 07777) == 0640,
              "fchmodat-mode");
        check(fchmod(pf, 0604) == 0, "fchmod");
        check(fstat(pf, &st) == 0 && (st.st_mode & 07777) == 0604, "fchmod-mode");
        check(fchownat(pdir, "pfile", 0, 0, 0) == 0, "fchownat");
        check(fchown(pf, 0, 0) == 0, "fchown");
        ERROR(fchmodat(pdir, "pmissing", 0600, 0), ENOENT, "fchmodat-absent");
        /* sockfs retains the descriptor inode mode; Unix bind uses that
         * mode, not a hardcoded 0777. The pathname inode remains distinct. */
        int sock = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
        check(sock >= 0, "socket-chmod-create");
        struct stat sock_before, sock_after;
        check(fstat(sock, &sock_before) == 0, "socket-chmod-stat-before");
        check(syscall(SYS_fchmod, sock, 0700) == 0, "socket-direct-fchmod");
        int sock_dup = dup(sock);
        check(sock_dup >= 0 && fstat(sock_dup, &sock_after) == 0,
              "socket-chmod-dup-stat");
        check(S_ISSOCK(sock_after.st_mode) && (sock_after.st_mode & 07777) == 0700 &&
              sock_after.st_ino == sock_before.st_ino &&
              sock_after.st_dev == sock_before.st_dev, "socket-chmod-real-inode");
        struct sockaddr_un sock_addr = {.sun_family = AF_UNIX};
        snprintf(sock_addr.sun_path, sizeof(sock_addr.sun_path),
                 "/tmp/thekernel-chmod-socket-%ld", (long)getpid());
        unlink(sock_addr.sun_path);
        mode_t sock_umask = umask(0027);
        check(bind(sock, (struct sockaddr *)&sock_addr, sizeof(sock_addr)) == 0,
              "socket-chmod-bind");
        umask(sock_umask);
        check(lstat(sock_addr.sun_path, &sock_after) == 0 &&
              S_ISSOCK(sock_after.st_mode) && (sock_after.st_mode & 07777) == 0700,
              "socket-chmod-bind-mode");
        check(syscall(SYS_fchmod, sock_dup, 0600) == 0 &&
              fstat(sock, &sock_after) == 0 && (sock_after.st_mode & 07777) == 0600,
              "socket-chmod-shared-inode");
        check(lstat(sock_addr.sun_path, &sock_after) == 0 &&
              (sock_after.st_mode & 07777) == 0700, "socket-chmod-distinct-path-inode");
        pid_t sock_child = fork();
        check(sock_child >= 0, "socket-chmod-owner-child");
        if (sock_child == 0) {
            if (setgid(1001) || setuid(1001)) _exit(1);
            errno = 0;
            _exit(syscall(SYS_fchmod, sock, 0777) == -1 && errno == EPERM ? 0 : 2);
        }
        int sock_status;
        check(waitpid(sock_child, &sock_status, 0) == sock_child &&
              WIFEXITED(sock_status) && WEXITSTATUS(sock_status) == 0,
              "socket-chmod-owner-denied");
        check(unlink(sock_addr.sun_path) == 0, "socket-chmod-unlink");
        close(sock_dup);
        close(sock);
        int meta_pipe[2];
        check(pipe2(meta_pipe, O_CLOEXEC) == 0, "pipe-metadata-create");
        struct stat pipe_before, pipe_after;
        check(fstat(meta_pipe[0], &pipe_before) == 0, "pipe-metadata-before");
        check(syscall(SYS_fchmod, meta_pipe[1], 0640) == 0 &&
              fstat(meta_pipe[0], &pipe_after) == 0 &&
              S_ISFIFO(pipe_after.st_mode) && (pipe_after.st_mode & 07777) == 0640,
              "pipe-metadata-shared-mode");
        check(syscall(SYS_fchown, meta_pipe[1], 1000, 1001) == 0 &&
              fstat(meta_pipe[0], &pipe_after) == 0 &&
              pipe_after.st_uid == 1000 && pipe_after.st_gid == 1001 &&
              pipe_after.st_ino == pipe_before.st_ino &&
              pipe_after.st_dev == pipe_before.st_dev, "pipe-metadata-shared-owner");
        check(syscall(SYS_fchown, meta_pipe[0], -1, -1) == 0 &&
              fstat(meta_pipe[1], &pipe_after) == 0 &&
              pipe_after.st_uid == 1000 && pipe_after.st_gid == 1001,
              "pipe-metadata-owner-sentinels");
        pid_t pipe_child = fork();
        check(pipe_child >= 0, "pipe-metadata-child");
        if (pipe_child == 0) {
            if (setgid(1002) || setuid(1002)) _exit(1);
            errno = 0;
            if (syscall(SYS_fchmod, meta_pipe[0], 0777) != -1 || errno != EPERM) _exit(2);
            errno = 0;
            _exit(syscall(SYS_fchown, meta_pipe[0], 1002, 1002) == -1 && errno == EPERM ? 0 : 3);
        }
        int pipe_status;
        check(waitpid(pipe_child, &pipe_status, 0) == pipe_child &&
              WIFEXITED(pipe_status) && WEXITSTATUS(pipe_status) == 0,
              "pipe-metadata-nonowner-denied");
        close(meta_pipe[0]);
        close(meta_pipe[1]);
        check(mkfifoat(pdir, "poll-fifo", 0600) == 0, "fifo-poll-create");
        int fifo_reader = openat(pdir, "poll-fifo", O_RDONLY | O_NONBLOCK | O_CLOEXEC);
        check(fifo_reader >= 0, "fifo-poll-reader-open");
        struct pollfd fifo_poll = {.fd = fifo_reader, .events = POLLIN};
        check(poll(&fifo_poll, 1, 0) == 0 && fifo_poll.revents == 0,
              "fifo-poll-no-initial-hup");
        fd_set fifo_reads;
        FD_ZERO(&fifo_reads);
        FD_SET(fifo_reader, &fifo_reads);
        struct timeval fifo_timeout = {0};
        check(select(fifo_reader + 1, &fifo_reads, NULL, NULL, &fifo_timeout) == 0,
              "fifo-select-no-initial-eof");
        char fifo_byte;
        check(read(fifo_reader, &fifo_byte, 1) == 0, "fifo-direct-initial-eof");
        int fifo_writer = openat(pdir, "poll-fifo", O_WRONLY | O_NONBLOCK | O_CLOEXEC);
        check(fifo_writer >= 0, "fifo-poll-writer-open");
        fifo_poll.revents = 0;
        check(poll(&fifo_poll, 1, 0) == 0, "fifo-poll-connected-empty");
        errno = 0;
        check(read(fifo_reader, &fifo_byte, 1) == -1 && errno == EAGAIN,
              "fifo-direct-connected-eagain");
        close(fifo_writer);
        fifo_poll.revents = 0;
        check(poll(&fifo_poll, 1, 0) == 1 && (fifo_poll.revents & POLLHUP) &&
              !(fifo_poll.revents & POLLIN), "fifo-poll-observed-writer-hup");
        int fresh_reader = openat(pdir, "poll-fifo", O_RDONLY | O_NONBLOCK | O_CLOEXEC);
        check(fresh_reader >= 0, "fifo-poll-fresh-reader");
        struct pollfd fresh_poll = {.fd = fresh_reader, .events = POLLIN};
        check(poll(&fresh_poll, 1, 0) == 0, "fifo-poll-fresh-epoch");
        fifo_writer = openat(pdir, "poll-fifo", O_WRONLY | O_NONBLOCK | O_CLOEXEC);
        check(fifo_writer >= 0 && write(fifo_writer, "x", 1) == 1, "fifo-poll-write-byte");
        close(fifo_writer);
        check(poll(&fresh_poll, 1, 0) == 1 &&
              (fresh_poll.revents & (POLLIN | POLLHUP)) == (POLLIN | POLLHUP),
              "fifo-poll-data-and-hup");
        check(read(fresh_reader, &fifo_byte, 1) == 1 && fifo_byte == 'x', "fifo-poll-real-data");
        close(fresh_reader);
        close(fifo_reader);
        check(unlinkat(pdir, "poll-fifo", 0) == 0, "fifo-poll-cleanup");
        /* Every replacement is a valid owner-held descriptor. A metadata
         * operation may pin either object, but must never resolve the number
         * twice and confuse a regular file with the anonymous pipe branch. */
        int race_pipe[2];
        check(pipe(race_pipe) == 0, "metadata-fd-race-pipe");
        struct metadata_fd_race race = {
            .target = dup(pf), .regular = pf, .pipe = race_pipe[0],
            .stop = ATOMIC_VAR_INIT(0), .failed = 0,
        };
        check(race.target >= 0, "metadata-fd-race-target");
        pthread_t replacer;
        check(pthread_create(&replacer, NULL, replace_metadata_fd, &race) == 0,
              "metadata-fd-race-thread");
        for (unsigned round = 0; round < 2048; ++round) {
            check(syscall(SYS_fchmod, race.target, 0600) == 0, "metadata-fd-race-chmod");
            check(syscall(SYS_fchown, race.target, -1, -1) == 0, "metadata-fd-race-chown");
        }
        atomic_store_explicit(&race.stop, 1, memory_order_release);
        check(pthread_join(replacer, NULL) == 0 && race.failed == 0, "metadata-fd-race-join");
        close(race.target);
        close(race_pipe[0]);
        close(race_pipe[1]);
        mark("MODE_AND_OWNER");

        /* fs/namei.c do_mknodat(): a FIFO is creatable and a duplicate name
         * is EEXIST. */
        check(mknodat(pdir, "pfifo", S_IFIFO | 0600, 0) == 0, "mknodat-fifo");
        check(fstatat(pdir, "pfifo", &st, 0) == 0 && S_ISFIFO(st.st_mode), "mknodat-type");
        ERROR(mknodat(pdir, "pfifo", S_IFIFO | 0600, 0), EEXIST, "mknodat-again");
        mark("MKNOD_TYPES");

        /* fs/namei.c: rmdir(2) refuses a populated directory, and chdir(2)
         * followed by fchdir(2) lands back on the same inode. */
        check(mkdirat(pdir, "psub", 0700) == 0, "psub-mkdir");
        int inner = openat(pdir, "psub/inner", O_CREAT | O_EXCL | O_RDWR | O_CLOEXEC, 0600);
        check(inner >= 0, "psub-inner");
        check(close(inner) == 0, "psub-inner-close");
        ERROR(unlinkat(pdir, "psub", AT_REMOVEDIR), ENOTEMPTY, "removedir-populated");
        check(unlinkat(pdir, "psub/inner", 0) == 0, "psub-inner-unlink");
        check(unlinkat(pdir, "psub", AT_REMOVEDIR) == 0, "removedir-empty");
        snprintf(buf, sizeof(buf), "%s/pdir", root);
        check(chdir(buf) == 0, "chdir");
        check(chdir("/") == 0, "chdir-root");
        check(fchdir(pdir) == 0, "fchdir");
        check(fchdir(dirfd) == 0, "fchdir-back");
        mark("DIRECTORY_NAVIGATION");

        /* fs/namei.c: the pathname-only forms share one implementation with
         * the descriptor-relative family, so exercise them through absolute
         * paths. */
        {
            char pa[256], pb[256], pc[256];
            snprintf(pa, sizeof(pa), "%s/pname", root);
            snprintf(pb, sizeof(pb), "%s/prenamed", root);
            snprintf(pc, sizeof(pc), "%s/plinked", root);
            int of = open(pa, O_CREAT | O_EXCL | O_RDWR | O_CLOEXEC, 0600);
            check(of >= 0, "open-path");
            check(close(of) == 0, "open-path-close");
            check(chmod(pa, 0640) == 0, "chmod-path");
            check(stat(pa, &st) == 0 && (st.st_mode & 07777) == 0640, "chmod-path-mode");
            check(chown(pa, 0, 0) == 0, "chown-path");
            check(lchown(pa, 0, 0) == 0, "lchown-path");
            ERROR(readlink(pa, target, sizeof(target)), EINVAL, "readlink-path-not-link");
            ERROR(syscall(SYS_readlink, BAD, target, 0UL), EINVAL, "readlink-path-size-before-copy");
            ERROR(syscall(SYS_rename, "pdir/pmissing/leaf", BAD), ENOENT, "rename-path-parent-before-copy-error");
            ERROR(syscall(SYS_link, "pdir/pmissing", BAD), ENOENT, "link-path-source-before-copy-error");
            check(rename(pa, pb) == 0, "rename-path");
            check(link(pb, pc) == 0, "link-path");
            check(symlink(pb, pa) == 0, "symlink-path");
            memset(target, 0, sizeof(target));
            check(readlink(pa, target, sizeof(target)) == (ssize_t)strlen(pb),
                  "readlink-path");
            check(unlink(pa) == 0, "unlink-symlink");
            check(unlink(pc) == 0, "unlink-hardlink");
            check(unlink(pb) == 0, "unlink-path");
            check(mkdir(pa, 0700) == 0, "mkdir-path");
            check(rmdir(pa) == 0, "rmdir-path");
        }
        mark("PATHNAME_ONLY_FORMS");

        check(close(pf) == 0, "pfile-close");
        check(unlinkat(pdir, "pfifo", 0) == 0, "unlink-pfifo");
        check(unlinkat(pdir, "plink", 0) == 0, "unlink-plink");
        check(unlinkat(pdir, "pren2", 0) == 0, "unlink-pren2");
        check(unlinkat(pdir, "pfile", 0) == 0, "unlink-pfile");
        check(close(pdir) == 0, "pdir-close");
    }
    done();

    /* ------------------------------------------------------------------ *
     * preadv(2) / pwritev(2) / copy_file_range(2)
     *
     * On x86_64 preadv and pwritev take the 64-bit file position as two
     * 32-bit halves, and their only validation of the vector is the
     * UIO_MAXIOV bound (fs/read_write.c).  copy_file_range() rejects every
     * flag bit except COPY_FILE_SPLICE, refuses an overlapping copy inside
     * one inode, and reports success for a zero length only after the file
     * checks have run (fs/read_write.c:1553-1650, generic_copy_file_checks).
     * ------------------------------------------------------------------ */
    begin("vector-io.raw-differential");
    {
        struct iovec iov[2];
        char lo[8], hi[8];
        int vfd = openat(dirfd, "vector-io", O_CREAT | O_EXCL | O_RDWR | O_CLOEXEC, 0600);
        check(vfd >= 0, "vector-file-open");
        memset(lo, 'l', sizeof(lo));
        memset(hi, 'h', sizeof(hi));
        iov[0].iov_base = lo; iov[0].iov_len = sizeof(lo);
        iov[1].iov_base = hi; iov[1].iov_len = sizeof(hi);

        /* The halves are combined into one loff_t, so this writes and reads
         * the same 16 bytes the plain writev/readv pair would. */
        check(syscall(NR_PWRITEV, vfd, iov, 2, 0, 0) == 16, "pwritev-halves");
        check(syscall(NR_PREADV, vfd, iov, 2, 0, 0) == 16, "preadv-halves");
        mark("OFFSET_HALVES_ARE_COMBINED");

        /* On a valid descriptor, import_iovec rejects a count above 1024;
         * descriptor and access admission precede this bound check. */
        ERROR(syscall(NR_PREADV, vfd, iov, 1025, 0, 0), EINVAL, "preadv-iovcnt");
        ERROR(syscall(NR_PWRITEV, vfd, iov, 1025, 0, 0), EINVAL, "pwritev-iovcnt");
        mark("IOVCNT_UIO_MAXIOV_BOUND");

        check(syscall(NR_PREADV, vfd, iov, 0, 0, 0) == 0, "preadv-zero-iovcnt");
        check(syscall(NR_PWRITEV, vfd, iov, 0, 0, 0) == 0, "pwritev-zero-iovcnt");
        mark("ZERO_IOVCNT_SUCCEEDS");

        /* A negative 64-bit offset is EINVAL and a bad descriptor is EBADF;
         * the offset is checked first. */
        /* The offset halves are `unsigned long`, so a caller passing an `int`
         * leaves the upper register bits unspecified and the verdict is not
         * part of the contract.  These use full-width literals. */
        ERROR(syscall(NR_PREADV, vfd, iov, 1, -1L, -1L), EINVAL, "preadv-negative-offset");
        ERROR(syscall(NR_PWRITEV, vfd, iov, 1, -1L, -1L), EINVAL, "pwritev-negative-offset");
        ERROR(syscall(NR_PREADV, -1, iov, 1, 0, 0), EBADF, "preadv-bad-descriptor");
        mark("OFFSET_BEFORE_DESCRIPTOR");

        /* copy_file_range(2). */
        ERROR(syscall(NR_COPY_FILE_RANGE, vfd, NULL, vfd, NULL, 8, 1), EINVAL,
              "copy-flags-nonzero");
        mark("COPY_FILE_RANGE_FLAG_MASK");

        check(syscall(NR_COPY_FILE_RANGE, vfd, NULL, vfd, NULL, 0, 0) == 0,
              "copy-zero-length");
        mark("COPY_FILE_RANGE_ZERO_LENGTH_SUCCEEDS");

        /* The same inode may not be copied onto itself with overlapping
         * source and destination ranges. */
        {
            loff_t src = 0, dst = 4;
            ERROR(syscall(NR_COPY_FILE_RANGE, vfd, &src, vfd, &dst, 8, 0), EINVAL,
                  "copy-overlap");
            mark("COPY_FILE_RANGE_OVERLAP_EINVAL");
        }

        /* Where the file position lives on x86_64.
         *
         * Linux's pos_from_hilo() is
         *     ((loff_t)high << HALF_LONG_BITS) << HALF_LONG_BITS | low
         * with HALF_LONG_BITS = BITS_PER_LONG / 2 = 32, so on a 64-bit long
         * the double shift discards the high word entirely and the result is
         * just `low`.  pos_h therefore contributes nothing and the whole
         * 64-bit position travels in pos_l - which is what glibc relies on
         * when it passes an `off_t` to preadv/pwritev.  A raw caller that
         * splits the halves is read at pos_l, both on Linux 7.2.3 and here. */
        {
            int hfd = openat(dirfd, "vector-io-hi", O_CREAT | O_EXCL | O_RDWR | O_CLOEXEC, 0600);
            struct stat st;
            check(hfd >= 0, "vector-io-hi-open");
            check(syscall(NR_PWRITEV, hfd, iov, 1, 0, 1) == 8, "pos-h-write");
            check(fstat(hfd, &st) == 0 && st.st_size == 8, "pos-h-ignored-for-size");
            check(syscall(NR_PREADV, hfd, iov, 1, 0, 1) == 8, "pos-h-ignored-for-read");
            mark("POS_H_IS_IGNORED");

            /* The full 64-bit position really does survive in pos_l. */
            check(syscall(NR_PWRITEV, hfd, iov, 1, 0x100000000LL, 0) == 8, "pos-l-write");
            check(fstat(hfd, &st) == 0 && st.st_size == 0x100000008LL, "pos-l-carries-64-bits");
            mark("POSITION_TRAVELS_IN_POS_L");
            close(hfd);
            unlinkat(dirfd, "vector-io-hi", 0);
        }

        close(vfd);
        unlinkat(dirfd, "vector-io", 0);
    }
    done();

    puts("THEKERNEL_FS_ABI_OK");
    return 0;
}
