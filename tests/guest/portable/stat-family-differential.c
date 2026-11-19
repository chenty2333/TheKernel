#define _GNU_SOURCE

#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

enum { NR_STAT = 4, NR_FSTAT = 5, NR_LSTAT = 6, NR_STATFS = 137, NR_FSTATFS = 138 };
enum { EXT4_MAGIC = 0xef53, ST_RDONLY = 0x01, ST_VALID = 0x20, POISON = 0xa5 };
#define BAD ((void *)(uintptr_t)1)

/* Linux v7.2.3 arch/x86/include/uapi/asm/stat.h:83-112 and
 * include/uapi/asm-generic/statfs.h:23-36; do not depend on libc stat wrappers. */
struct raw_stat {
    uint64_t dev, ino, nlink;
    uint32_t mode, uid, gid, pad;
    uint64_t rdev;
    int64_t size, blksize, blocks;
    uint64_t atime_sec, atime_nsec, mtime_sec, mtime_nsec, ctime_sec, ctime_nsec;
    int64_t unused[3];
};

struct raw_statfs {
    int64_t type, bsize;
    uint64_t blocks, bfree, bavail, files, ffree;
    int32_t fsid[2];
    int64_t namelen, frsize, flags, spare[4];
};

_Static_assert(sizeof(struct raw_stat) == 144 && offsetof(struct raw_stat, unused) == 120,
               "native x86_64 stat layout");
_Static_assert(sizeof(struct raw_statfs) == 120 && offsetof(struct raw_statfs, spare) == 88,
               "native x86_64 statfs layout");

static const char *active = "stat-family.setup";
static const char basename_data[] = "data.bin";
static const char data[] = "stat-family payload";
static char dir[PATH_MAX], file[PATH_MAX], linkname[PATH_MAX], missing[PATH_MAX];
static int dir_created;
static int fd = -1;

static void cleanup(void) {
    if (fd >= 0) (void)close(fd);
    if (dir_created) {
        (void)unlink(linkname);
        (void)unlink(file);
        (void)rmdir(dir);
    }
}

static void check(int ok, const char *stage) {
    if (!ok) {
        fprintf(stderr, "THEKERNEL_STAT_FAMILY_FAIL %s %s errno=%d (%s)\n",
                active, stage, errno, strerror(errno));
        exit(1);
    }
}

#define EXPECT_ERR(call, expected, stage) do {                                   \
    errno = 0;                                                                   \
    long result_ = (call);                                                       \
    if (result_ != -1 || errno != (expected)) {                                  \
        int got_ = errno;                                                        \
        fprintf(stderr, "THEKERNEL_STAT_FAMILY_FAIL %s %s ret=%ld errno=%d expected=%d\n", \
                active, (stage), result_, got_, (expected));                     \
        exit(1);                                                                \
    }                                                                           \
} while (0)

static void begin(const char *name) {
    active = name;
    printf("THEKERNEL_ABI_CASE %s\n", active);
}

static void mark(const char *name) {
    printf("THEKERNEL_ABI_ASSERT %s %s pass\n", active, name);
}

static void done(void) { printf("THEKERNEL_ABI_RESULT %s pass\n", active); }

static int filled_with(const void *record, size_t len, unsigned char value) {
    const unsigned char *bytes = record;
    for (size_t i = 0; i < len; ++i)
        if (bytes[i] != value) return 0;
    return 1;
}

/* Lookup and provider errors return before any native copyout. */
static void path_errors(int nr, const char *valid, void *out, size_t size) {
    memset(out, POISON, size);
    EXPECT_ERR(syscall(nr, BAD, out), EFAULT, "bad-input-path");
    EXPECT_ERR(syscall(nr, NULL, out), EFAULT, "null-input-path");
    EXPECT_ERR(syscall(nr, missing, out), ENOENT, "missing-input-path");
    EXPECT_ERR(syscall(nr, missing, BAD), ENOENT, "missing-before-copyout");
    EXPECT_ERR(syscall(nr, "", BAD), ENOENT, "empty-before-copyout");
    EXPECT_ERR(syscall(nr, valid, BAD), EFAULT, "valid-path-bad-copyout");
    check(filled_with(out, size, POISON), "path-errors-preserve-output");
}

static void fd_errors(int nr, void *out, size_t size) {
    memset(out, POISON, size);
    EXPECT_ERR(syscall(nr, AT_FDCWD, out), EBADF, "not-a-directory-fd-syscall");
    EXPECT_ERR(syscall(nr, AT_FDCWD, BAD), EBADF, "invalid-fd-before-copyout");
    EXPECT_ERR(syscall(nr, fd, BAD), EFAULT, "valid-fd-bad-copyout");
    check(filled_with(out, size, POISON), "fd-error-preserves-output");
}

static void stat_layout(const struct raw_stat *out, uint64_t guard) {
    check(out->pad == 0 && filled_with(out->unused, sizeof(out->unused), 0) &&
          guard == UINT64_C(0xa5a5a5a5a5a5a5a5), "native-stat-copyout-width-and-padding");
    check(out->atime_nsec < 1000000000 && out->mtime_nsec < 1000000000 &&
          out->ctime_nsec < 1000000000, "native-stat-nanosecond-range");
}

static int same_file(const struct raw_stat *left, const struct raw_stat *right) {
    return left->dev == right->dev && left->ino == right->ino && left->mode == right->mode &&
           left->uid == right->uid && left->gid == right->gid && left->size == right->size;
}

/* Linux ext4 supplies the geometry and counters; VFS supplies flags and the
 * unreported fragment size (fs/ext4/super.c:6958-6984, fs/statfs.c:49-69).
 * Do not compare free counts, fsid or mount options between the two boots. */
static void ext4_geometry(const struct raw_statfs *out, uint64_t guard) {
    check(out->type == EXT4_MAGIC, "ext4-fixture-required");
    check(out->bsize >= 1024 && (out->bsize & (out->bsize - 1)) == 0 &&
          out->namelen == 255, "ext4-block-and-name-geometry");
    check(out->frsize == out->bsize, "ext4-fragment-size-fallback");
    check((out->flags & (ST_VALID | ST_RDONLY)) == ST_VALID, "valid-writable-mount-flags");
    check(out->blocks > 0 && out->bavail <= out->bfree && out->bfree <= out->blocks &&
          out->files > 0 && out->ffree <= out->files, "ext4-counter-bounds");
    check(filled_with(out->spare, sizeof(out->spare), 0) &&
          guard == UINT64_C(0xa5a5a5a5a5a5a5a5), "native-statfs-copyout-width-and-padding");
}

int main(void) {
    const char *base = getenv("TMPDIR");
    if (!base || !*base) base = "/root";
    int len = snprintf(dir, sizeof(dir), "%s/thekernel-stat-family-XXXXXX", base);
    check(len > 0 && (size_t)len < sizeof(dir), "fixture-template");
    check(atexit(cleanup) == 0, "register-cleanup");
    check(mkdtemp(dir) != NULL, "make-fixture-directory");
    dir_created = 1;
    len = snprintf(file, sizeof(file), "%s/%s", dir, basename_data);
    check(len > 0 && (size_t)len < sizeof(file), "file-path");
    len = snprintf(linkname, sizeof(linkname), "%s/link", dir);
    check(len > 0 && (size_t)len < sizeof(linkname), "symlink-path");
    len = snprintf(missing, sizeof(missing), "%s/absent", dir);
    check(len > 0 && (size_t)len < sizeof(missing), "missing-path");
    fd = open(file, O_CREAT | O_EXCL | O_RDWR | O_CLOEXEC, 0600);
    check(fd >= 0 && fchmod(fd, 0640) == 0, "create-regular-file-mode");
    check(write(fd, data, sizeof(data) - 1) == (ssize_t)sizeof(data) - 1 &&
          lseek(fd, 2, SEEK_SET) == 2, "write-file-and-set-offset");
    check(symlink(basename_data, linkname) == 0, "create-relative-symlink");

    struct raw_stat original = {0};
    struct { struct raw_stat value; uint64_t guard; } st;
    begin("stat.raw-differential");
    long stat_result = syscall(NR_STAT, file, &original);
    int inode_matches = stat_result == 0 && original.mode == (S_IFREG | 0640) &&
          original.ino != 0 && original.nlink == 1 && original.size == (int64_t)sizeof(data) - 1 &&
          original.uid == geteuid() && original.rdev == 0 && original.blksize > 0;
    if (!inode_matches)
        fprintf(stderr, "stat-family inode: ret=%ld mode=%o ino=%llu nlink=%llu "
                "size=%lld uid=%u rdev=%llu blksize=%lld\n",
                stat_result, original.mode, (unsigned long long)original.ino,
                (unsigned long long)original.nlink, (long long)original.size, original.uid,
                (unsigned long long)original.rdev, (long long)original.blksize);
    check(inode_matches, "regular-inode-metadata");
    memset(&st, POISON, sizeof(st));
    check(syscall(NR_STAT, linkname, &st.value) == 0 && same_file(&original, &st.value) &&
          st.value.nlink == 1, "stat-follows-final-symlink");
    stat_layout(&st.value, st.guard);
    mark("FOLLOW_SYMLINK_METADATA");
    path_errors(NR_STAT, linkname, &st.value, sizeof(st.value));
    mark("PATH_BEFORE_COPYOUT");
    done();

    begin("lstat.raw-differential");
    check(unlink(file) == 0, "remove-symlink-target-while-fd-open");
    memset(&st, POISON, sizeof(st));
    check(syscall(NR_LSTAT, linkname, &st.value) == 0 && S_ISLNK(st.value.mode) &&
          st.value.dev == original.dev && st.value.ino != 0 && st.value.ino != original.ino &&
          st.value.nlink == 1 && st.value.size == (int64_t)sizeof(basename_data) - 1,
          "lstat-reports-dangling-symlink-itself");
    stat_layout(&st.value, st.guard);
    EXPECT_ERR(syscall(NR_STAT, linkname, &st.value), ENOENT, "stat-follows-dangling-symlink");
    mark("NOFOLLOW_SYMLINK_METADATA");
    path_errors(NR_LSTAT, linkname, &st.value, sizeof(st.value));
    mark("PATH_BEFORE_COPYOUT");
    done();

    begin("fstat.raw-differential");
    fd_errors(NR_FSTAT, &st.value, sizeof(st.value));
    mark("FD_BEFORE_COPYOUT");
    memset(&st, POISON, sizeof(st));
    check(syscall(NR_FSTAT, fd, &st.value) == 0 && same_file(&original, &st.value) &&
          st.value.nlink == 0, "fstat-reports-unlinked-open-inode");
    stat_layout(&st.value, st.guard);
    mark("RETAINED_INODE_METADATA");
    char readback[sizeof(data) - 3];
    check(lseek(fd, 0, SEEK_CUR) == 2 && read(fd, readback, sizeof(readback)) == (ssize_t)sizeof(readback) &&
          memcmp(readback, data + 2, sizeof(readback)) == 0, "fstat-keeps-offset-and-content");
    mark("FILE_STATE_PRESERVED");
    done();

    struct { struct raw_statfs value; uint64_t guard; } fs;
    begin("statfs.raw-differential");
    path_errors(NR_STATFS, dir, &fs.value, sizeof(fs.value));
    EXPECT_ERR(syscall(NR_STATFS, linkname, BAD), ENOENT, "statfs-follows-dangling-symlink");
    mark("PATH_BEFORE_COPYOUT");
    memset(&fs, POISON, sizeof(fs));
    check(syscall(NR_STATFS, dir, &fs.value) == 0, "statfs-fixture-path");
    ext4_geometry(&fs.value, fs.guard);
    struct raw_statfs by_path = fs.value;
    mark("EXT4_PATH_GEOMETRY");
    done();

    begin("fstatfs.raw-differential");
    fd_errors(NR_FSTATFS, &fs.value, sizeof(fs.value));
    mark("FD_BEFORE_COPYOUT");
    memset(&fs, POISON, sizeof(fs));
    check(syscall(NR_FSTATFS, fd, &fs.value) == 0, "fstatfs-unlinked-open-file");
    ext4_geometry(&fs.value, fs.guard);
    check(memcmp(fs.value.fsid, by_path.fsid, sizeof(by_path.fsid)) == 0 &&
          fs.value.bsize == by_path.bsize && fs.value.blocks == by_path.blocks &&
          fs.value.files == by_path.files && fs.value.flags == by_path.flags,
          "same-mount-path-and-open-fd-geometry");
    mark("EXT4_RETAINED_FD_GEOMETRY");
    int closed = fd;
    check(close(fd) == 0, "close-retained-inode");
    fd = -1;
    EXPECT_ERR(syscall(NR_FSTATFS, closed, BAD), EBADF, "closed-fd-before-copyout");
    check(unlink(linkname) == 0 && rmdir(dir) == 0, "remove-symlink-and-fixture-directory");
    dir_created = 0;
    EXPECT_ERR(syscall(NR_STATFS, dir, &fs.value), ENOENT, "fixture-path-removed");
    mark("TEARDOWN");
    done();
    puts("THEKERNEL_STAT_FAMILY_OK");
    return 0;
}
