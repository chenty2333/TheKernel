#define _GNU_SOURCE
#include <errno.h>
#include <linux/futex.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <unistd.h>

/* Linux v7.2.3 kernel/futex/syscalls.c:28-105: set checks only size;
 * get resolves/authorizes the task, copies length, then copies the head.
 * kernel/futex/core.c exit_robust_list handles both list and pending entry.
 * All changed registrations are restored before returning to libc teardown.
 */
#define BAD ((void *)(uintptr_t)1)
static const char *active;
static void check(int good, const char *stage) {
    if (!good) {
        fprintf(stderr, "THEKERNEL_ROBUST_LIST_FAIL %s %s errno=%d\n", active, stage, errno);
        exit(1);
    }
}
#define ERROR(call, expected, stage) do { errno = 0; long r_ = (call); \
    check(r_ == -1 && errno == (expected), (stage)); } while (0)
static void begin(const char *name) { active = name; printf("THEKERNEL_ABI_CASE %s.raw-differential\n", name); }
static void mark(const char *name) { printf("THEKERNEL_ABI_ASSERT %s.raw-differential %s pass\n", active, name); }
static void done(void) { printf("THEKERNEL_ABI_RESULT %s.raw-differential pass\n", active); }

struct owner {
    struct robust_list_head head;
    struct robust_list node;
    uint32_t word;
};

static void owner_death(int pending) {
    struct owner *owner = mmap(NULL, 4096, PROT_READ | PROT_WRITE,
                              MAP_SHARED | MAP_ANONYMOUS, -1, 0);
    check(owner != MAP_FAILED, "shared-owner");
    owner->head.list.next = pending ? &owner->head.list : &owner->node;
    owner->head.futex_offset = offsetof(struct owner, word) - offsetof(struct owner, node);
    owner->head.list_op_pending = pending ? &owner->node : NULL;
    owner->node.next = &owner->head.list;
    pid_t pid = fork();
    check(pid >= 0, "owner-fork");
    if (pid == 0) {
        if (syscall(SYS_set_robust_list, &owner->head, sizeof(owner->head)) != 0)
            _exit(1);
        owner->word = (uint32_t)syscall(SYS_gettid) | FUTEX_WAITERS;
        syscall(SYS_exit, 0x12a);
        __builtin_unreachable();
    }
    int status;
    check(waitpid(pid, &status, 0) == pid && WIFEXITED(status) && WEXITSTATUS(status) == 42,
          "raw-exit-low-eight-status");
    check(owner->word == (FUTEX_WAITERS | FUTEX_OWNER_DIED), "owner-died-clears-tid");
    check(munmap(owner, 4096) == 0, "unmap-owner");
}

int main(void) {
    struct robust_list_head *saved, *head;
    size_t saved_len, len;
    active = "setup";
    check(syscall(SYS_get_robust_list, 0, &saved, &saved_len) == 0 && saved_len == 24,
          "save-libc-registration");
    begin("set_robust_list");
    ERROR(syscall(SYS_set_robust_list, BAD, 23), EINVAL, "size-before-pointer");
    check(syscall(SYS_get_robust_list, 0, &head, &len) == 0 && head == saved && len == saved_len,
          "rejected-set-keeps-registration");
    mark("SIZE_REJECTION_PRESERVES_STATE");
    check(syscall(SYS_set_robust_list, BAD, 24) == 0 &&
          syscall(SYS_get_robust_list, 0, &head, &len) == 0 && head == BAD && len == 24,
          "set-does-not-copy-head");
    check(syscall(SYS_set_robust_list, NULL, 24) == 0 &&
          syscall(SYS_get_robust_list, 0, &head, &len) == 0 && head == NULL && len == 24,
          "null-clears-registration");
    check(syscall(SYS_set_robust_list, saved, saved_len) == 0, "restore-registration");
    mark("POINTER_ONLY_PUBLICATION"); done();

    begin("get_robust_list");
    ERROR(syscall(SYS_get_robust_list, -1, BAD, BAD), ESRCH, "lookup-before-copyout");
    head = BAD;
    ERROR(syscall(SYS_get_robust_list, 0, &head, BAD), EFAULT, "length-copyout-first");
    check(head == BAD, "bad-length-preserves-head-output");
    len = 0;
    ERROR(syscall(SYS_get_robust_list, 0, BAD, &len), EFAULT, "head-copyout-second");
    check(len == 24, "length-visible-before-head-fault");
    mark("LOOKUP_LENGTH_HEAD_ORDER");
    check(syscall(SYS_get_robust_list, syscall(SYS_gettid), &head, &len) == 0 &&
          head == saved && len == 24, "explicit-self-tid");
    mark("CURRENT_AND_EXPLICIT_TID"); done();

    begin("exit");
    owner_death(0); mark("LIST_OWNER_DIED_AND_STATUS");
    owner_death(1); mark("PENDING_OWNER_DIED_AND_STATUS");
    done();
    puts("THEKERNEL_ROBUST_LIST_DIFFERENTIAL_OK");
    return 0;
}
