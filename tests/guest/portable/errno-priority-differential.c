/* Generated from abi/linux-x86_64/errno.toml by generate_errno.py. */
#include "../errno_priority_fixture.h"

int main(void) {
    int failed = 0, case_failed;
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-eventfd.raw-differential");
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("eventfd:FULL_TABLE", syscall(SYS_eventfd, 0), EMFILE, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-eventfd.raw-differential FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-eventfd.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-eventfd.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-eventfd2.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("eventfd2:INVALID_FD_FLAGS", syscall(SYS_eventfd2, 0, 0x2), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-eventfd2.raw-differential INVALID_FD_FLAGS pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("eventfd2:FULL_TABLE", syscall(SYS_eventfd2, 0, 0), EMFILE, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-eventfd2.raw-differential FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("eventfd2:INVALID_FD_FLAGS_AND_FULL_TABLE", syscall(SYS_eventfd2, 0, 0x2), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-eventfd2.raw-differential INVALID_FD_FLAGS_AND_FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-eventfd2.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-eventfd2.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-creat.raw-differential");
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("creat:FULL_TABLE", syscall(SYS_creat, "/dev/null", 0), EMFILE, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-creat.raw-differential FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("creat:UNREADABLE_NAME", syscall(SYS_creat, (const char *)1, 0), EFAULT, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-creat.raw-differential UNREADABLE_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("creat:EMPTY_NAME", syscall(SYS_creat, "", 0), ENOENT, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-creat.raw-differential EMPTY_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("creat:FULL_TABLE_AND_UNREADABLE_NAME", syscall(SYS_creat, (const char *)1, 0), EMFILE, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-creat.raw-differential FULL_TABLE_AND_UNREADABLE_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("creat:FULL_TABLE_AND_EMPTY_NAME", syscall(SYS_creat, "", 0), EMFILE, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-creat.raw-differential FULL_TABLE_AND_EMPTY_NAME pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-creat.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-creat.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-memfd_create.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("memfd_create:INVALID_FD_FLAGS", syscall(SYS_memfd_create, "ordinary", 8 | 0x20), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-memfd_create.raw-differential INVALID_FD_FLAGS pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("memfd_create:CONFLICTING_MEMFD_FLAGS", syscall(SYS_memfd_create, "ordinary", 0x18), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-memfd_create.raw-differential CONFLICTING_MEMFD_FLAGS pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("memfd_create:UNREADABLE_MEMFD_NAME", syscall(SYS_memfd_create, (const char *)1, 8), EFAULT, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-memfd_create.raw-differential UNREADABLE_MEMFD_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("memfd_create:LONG_MEMFD_NAME", syscall(SYS_memfd_create, "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx", 8), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-memfd_create.raw-differential LONG_MEMFD_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("memfd_create:FULL_TABLE", syscall(SYS_memfd_create, "ordinary", 8), EMFILE, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-memfd_create.raw-differential FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("memfd_create:INVALID_FD_FLAGS_AND_UNREADABLE_MEMFD_NAME", syscall(SYS_memfd_create, (const char *)1, 8 | 0x20), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-memfd_create.raw-differential INVALID_FD_FLAGS_AND_UNREADABLE_MEMFD_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("memfd_create:INVALID_FD_FLAGS_AND_FULL_TABLE", syscall(SYS_memfd_create, "ordinary", 8 | 0x20), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-memfd_create.raw-differential INVALID_FD_FLAGS_AND_FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("memfd_create:CONFLICTING_MEMFD_FLAGS_AND_UNREADABLE_MEMFD_NAME", syscall(SYS_memfd_create, (const char *)1, 0x18), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-memfd_create.raw-differential CONFLICTING_MEMFD_FLAGS_AND_UNREADABLE_MEMFD_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("memfd_create:CONFLICTING_MEMFD_FLAGS_AND_FULL_TABLE", syscall(SYS_memfd_create, "ordinary", 0x18), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-memfd_create.raw-differential CONFLICTING_MEMFD_FLAGS_AND_FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("memfd_create:UNREADABLE_MEMFD_NAME_AND_FULL_TABLE", syscall(SYS_memfd_create, (const char *)1, 8), EFAULT, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-memfd_create.raw-differential UNREADABLE_MEMFD_NAME_AND_FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("memfd_create:LONG_MEMFD_NAME_AND_FULL_TABLE", syscall(SYS_memfd_create, "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx", 8), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-memfd_create.raw-differential LONG_MEMFD_NAME_AND_FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-memfd_create.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-memfd_create.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-select.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("select:UNREADABLE_SELECT_TIMEOUT", syscall(SYS_select, 1, NULL, NULL, NULL, (void *)1), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-select.raw-differential UNREADABLE_SELECT_TIMEOUT pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("select:INVALID_SELECT_TIMEOUT", syscall(SYS_select, 1, NULL, NULL, NULL, negative_usec), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-select.raw-differential INVALID_SELECT_TIMEOUT pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("select:NEGATIVE_SELECT_NFDS", syscall(SYS_select, -1, NULL, NULL, NULL, immediate_timeout), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-select.raw-differential NEGATIVE_SELECT_NFDS pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("select:UNREADABLE_SELECT_FDSET", syscall(SYS_select, 1, (void *)1, NULL, NULL, immediate_timeout), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-select.raw-differential UNREADABLE_SELECT_FDSET pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("select:UNREADABLE_SELECT_TIMEOUT_AND_NEGATIVE_SELECT_NFDS", syscall(SYS_select, -1, NULL, NULL, NULL, (void *)1), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-select.raw-differential UNREADABLE_SELECT_TIMEOUT_AND_NEGATIVE_SELECT_NFDS pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("select:INVALID_SELECT_TIMEOUT_AND_UNREADABLE_SELECT_FDSET", syscall(SYS_select, 1, (void *)1, NULL, NULL, negative_usec), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-select.raw-differential INVALID_SELECT_TIMEOUT_AND_UNREADABLE_SELECT_FDSET pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("select:NEGATIVE_SELECT_NFDS_AND_UNREADABLE_SELECT_FDSET", syscall(SYS_select, -1, (void *)1, NULL, NULL, immediate_timeout), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-select.raw-differential NEGATIVE_SELECT_NFDS_AND_UNREADABLE_SELECT_FDSET pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-select.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-select.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-stat.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("stat:UNREADABLE_NAME", syscall(SYS_stat, (const char *)1, scratch), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-stat.raw-differential UNREADABLE_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("stat:EMPTY_NAME", syscall(SYS_stat, "", scratch), ENOENT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-stat.raw-differential EMPTY_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("stat:UNWRITABLE_STAT", syscall(SYS_stat, "/dev/null", (void *)1), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-stat.raw-differential UNWRITABLE_STAT pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("stat:EMPTY_NAME_AND_UNWRITABLE_STAT", syscall(SYS_stat, "", (void *)1), ENOENT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-stat.raw-differential EMPTY_NAME_AND_UNWRITABLE_STAT pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-stat.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-stat.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-fstat.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("fstat:MISSING_FD", syscall(SYS_fstat, -1, scratch), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-fstat.raw-differential MISSING_FD pass");
    if (restore_fds()) return 1;
    {
        int control_fd = open("/dev/null", O_RDONLY | O_CLOEXEC);
        if (control_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("fstat:UNWRITABLE_STAT", syscall(SYS_fstat, control_fd, (void *)1), EFAULT, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-fstat.raw-differential UNWRITABLE_STAT pass");
        if (restore_fds()) return 1;
        if (close(control_fd)) return 1;
    }
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("fstat:MISSING_FD_AND_UNWRITABLE_STAT", syscall(SYS_fstat, -1, (void *)1), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-fstat.raw-differential MISSING_FD_AND_UNWRITABLE_STAT pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-fstat.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-fstat.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-lstat.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("lstat:UNREADABLE_NAME", syscall(SYS_lstat, (const char *)1, scratch), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-lstat.raw-differential UNREADABLE_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("lstat:EMPTY_NAME", syscall(SYS_lstat, "", scratch), ENOENT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-lstat.raw-differential EMPTY_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("lstat:UNWRITABLE_STAT", syscall(SYS_lstat, "/dev/null", (void *)1), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-lstat.raw-differential UNWRITABLE_STAT pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("lstat:EMPTY_NAME_AND_UNWRITABLE_STAT", syscall(SYS_lstat, "", (void *)1), ENOENT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-lstat.raw-differential EMPTY_NAME_AND_UNWRITABLE_STAT pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-lstat.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-lstat.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-newfstatat.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("newfstatat:INVALID_STAT_FLAG", syscall(SYS_newfstatat, AT_FDCWD, "/dev/null", scratch, 0x1), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-newfstatat.raw-differential INVALID_STAT_FLAG pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("newfstatat:UNREADABLE_NAME", syscall(SYS_newfstatat, AT_FDCWD, (const char *)1, scratch, 0), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-newfstatat.raw-differential UNREADABLE_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("newfstatat:EMPTY_NAME", syscall(SYS_newfstatat, AT_FDCWD, "", scratch, 0), ENOENT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-newfstatat.raw-differential EMPTY_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("newfstatat:UNWRITABLE_STAT", syscall(SYS_newfstatat, AT_FDCWD, "/dev/null", (void *)1, 0), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-newfstatat.raw-differential UNWRITABLE_STAT pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("newfstatat:INVALID_STAT_FLAG_AND_UNREADABLE_NAME", syscall(SYS_newfstatat, AT_FDCWD, (const char *)1, scratch, 0x1), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-newfstatat.raw-differential INVALID_STAT_FLAG_AND_UNREADABLE_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("newfstatat:INVALID_STAT_FLAG_AND_EMPTY_NAME", syscall(SYS_newfstatat, AT_FDCWD, "", scratch, 0x1), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-newfstatat.raw-differential INVALID_STAT_FLAG_AND_EMPTY_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("newfstatat:INVALID_STAT_FLAG_AND_UNWRITABLE_STAT", syscall(SYS_newfstatat, AT_FDCWD, "/dev/null", (void *)1, 0x1), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-newfstatat.raw-differential INVALID_STAT_FLAG_AND_UNWRITABLE_STAT pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("newfstatat:EMPTY_NAME_AND_UNWRITABLE_STAT", syscall(SYS_newfstatat, AT_FDCWD, "", (void *)1, 0), ENOENT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-newfstatat.raw-differential EMPTY_NAME_AND_UNWRITABLE_STAT pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-newfstatat.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-newfstatat.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-access.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("access:INVALID_MODE", syscall(SYS_access, "/dev/null", 0x8), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-access.raw-differential INVALID_MODE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("access:UNREADABLE_NAME", syscall(SYS_access, (const char *)1, 0), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-access.raw-differential UNREADABLE_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("access:EMPTY_NAME", syscall(SYS_access, "", 0), ENOENT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-access.raw-differential EMPTY_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("access:INVALID_MODE_AND_UNREADABLE_NAME", syscall(SYS_access, (const char *)1, 0x8), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-access.raw-differential INVALID_MODE_AND_UNREADABLE_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("access:INVALID_MODE_AND_EMPTY_NAME", syscall(SYS_access, "", 0x8), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-access.raw-differential INVALID_MODE_AND_EMPTY_NAME pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-access.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-access.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-faccessat.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("faccessat:INVALID_MODE", syscall(SYS_faccessat, AT_FDCWD, "/dev/null", 0x8), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-faccessat.raw-differential INVALID_MODE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("faccessat:UNREADABLE_NAME", syscall(SYS_faccessat, AT_FDCWD, (const char *)1, 0), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-faccessat.raw-differential UNREADABLE_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("faccessat:EMPTY_NAME", syscall(SYS_faccessat, AT_FDCWD, "", 0), ENOENT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-faccessat.raw-differential EMPTY_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("faccessat:INVALID_MODE_AND_UNREADABLE_NAME", syscall(SYS_faccessat, AT_FDCWD, (const char *)1, 0x8), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-faccessat.raw-differential INVALID_MODE_AND_UNREADABLE_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("faccessat:INVALID_MODE_AND_EMPTY_NAME", syscall(SYS_faccessat, AT_FDCWD, "", 0x8), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-faccessat.raw-differential INVALID_MODE_AND_EMPTY_NAME pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-faccessat.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-faccessat.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-faccessat2.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("faccessat2:INVALID_MODE", syscall(SYS_faccessat2, AT_FDCWD, "/dev/null", 0x8, 0), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-faccessat2.raw-differential INVALID_MODE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("faccessat2:INVALID_AT_FLAGS", syscall(SYS_faccessat2, AT_FDCWD, "/dev/null", 0, 0x1), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-faccessat2.raw-differential INVALID_AT_FLAGS pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("faccessat2:UNREADABLE_NAME", syscall(SYS_faccessat2, AT_FDCWD, (const char *)1, 0, 0), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-faccessat2.raw-differential UNREADABLE_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("faccessat2:EMPTY_NAME", syscall(SYS_faccessat2, AT_FDCWD, "", 0, 0), ENOENT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-faccessat2.raw-differential EMPTY_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("faccessat2:INVALID_MODE_AND_UNREADABLE_NAME", syscall(SYS_faccessat2, AT_FDCWD, (const char *)1, 0x8, 0), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-faccessat2.raw-differential INVALID_MODE_AND_UNREADABLE_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("faccessat2:INVALID_MODE_AND_EMPTY_NAME", syscall(SYS_faccessat2, AT_FDCWD, "", 0x8, 0), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-faccessat2.raw-differential INVALID_MODE_AND_EMPTY_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("faccessat2:INVALID_AT_FLAGS_AND_UNREADABLE_NAME", syscall(SYS_faccessat2, AT_FDCWD, (const char *)1, 0, 0x1), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-faccessat2.raw-differential INVALID_AT_FLAGS_AND_UNREADABLE_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("faccessat2:INVALID_AT_FLAGS_AND_EMPTY_NAME", syscall(SYS_faccessat2, AT_FDCWD, "", 0, 0x1), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-faccessat2.raw-differential INVALID_AT_FLAGS_AND_EMPTY_NAME pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-faccessat2.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-faccessat2.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-statfs.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("statfs:UNREADABLE_PATHNAME", syscall(SYS_statfs, (const char *)1, scratch), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-statfs.raw-differential UNREADABLE_PATHNAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("statfs:EMPTY_PATHNAME", syscall(SYS_statfs, "", scratch), ENOENT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-statfs.raw-differential EMPTY_PATHNAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("statfs:UNWRITABLE_STATFS", syscall(SYS_statfs, ".", (void *)1), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-statfs.raw-differential UNWRITABLE_STATFS pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("statfs:EMPTY_PATHNAME_AND_UNWRITABLE_STATFS", syscall(SYS_statfs, "", (void *)1), ENOENT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-statfs.raw-differential EMPTY_PATHNAME_AND_UNWRITABLE_STATFS pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-statfs.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-statfs.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-fstatfs.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("fstatfs:MISSING_FD", syscall(SYS_fstatfs, -1, scratch), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-fstatfs.raw-differential MISSING_FD pass");
    if (restore_fds()) return 1;
    {
        int directory_fd = open(".", O_RDONLY | O_DIRECTORY | O_CLOEXEC);
        if (directory_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("fstatfs:UNWRITABLE_STATFS", syscall(SYS_fstatfs, directory_fd, (void *)1), EFAULT, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-fstatfs.raw-differential UNWRITABLE_STATFS pass");
        if (restore_fds()) return 1;
        if (close(directory_fd)) return 1;
    }
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("fstatfs:MISSING_FD_AND_UNWRITABLE_STATFS", syscall(SYS_fstatfs, -1, (void *)1), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-fstatfs.raw-differential MISSING_FD_AND_UNWRITABLE_STATFS pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-fstatfs.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-fstatfs.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-statx.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("statx:STATX_RESERVED_MASK", syscall(SYS_statx, AT_FDCWD, "/dev/null", 0, 0x80000000, scratch), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-statx.raw-differential STATX_RESERVED_MASK pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("statx:STATX_BAD_SYNC", syscall(SYS_statx, AT_FDCWD, "/dev/null", 0x6000, 0, scratch), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-statx.raw-differential STATX_BAD_SYNC pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("statx:INVALID_FD_FLAGS", syscall(SYS_statx, AT_FDCWD, "/dev/null", 0x1, 0, scratch), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-statx.raw-differential INVALID_FD_FLAGS pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("statx:UNREADABLE_NAME", syscall(SYS_statx, AT_FDCWD, (const char *)1, 0, 0, scratch), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-statx.raw-differential UNREADABLE_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("statx:EMPTY_NAME", syscall(SYS_statx, AT_FDCWD, "", 0, 0, scratch), ENOENT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-statx.raw-differential EMPTY_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("statx:UNWRITABLE_STATX", syscall(SYS_statx, AT_FDCWD, "/dev/null", 0, 0, (void *)1), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-statx.raw-differential UNWRITABLE_STATX pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("statx:STATX_RESERVED_MASK_AND_UNREADABLE_NAME", syscall(SYS_statx, AT_FDCWD, (const char *)1, 0, 0x80000000, scratch), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-statx.raw-differential STATX_RESERVED_MASK_AND_UNREADABLE_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("statx:STATX_RESERVED_MASK_AND_EMPTY_NAME", syscall(SYS_statx, AT_FDCWD, "", 0, 0x80000000, scratch), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-statx.raw-differential STATX_RESERVED_MASK_AND_EMPTY_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("statx:STATX_RESERVED_MASK_AND_UNWRITABLE_STATX", syscall(SYS_statx, AT_FDCWD, "/dev/null", 0, 0x80000000, (void *)1), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-statx.raw-differential STATX_RESERVED_MASK_AND_UNWRITABLE_STATX pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("statx:STATX_BAD_SYNC_AND_UNREADABLE_NAME", syscall(SYS_statx, AT_FDCWD, (const char *)1, 0x6000, 0, scratch), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-statx.raw-differential STATX_BAD_SYNC_AND_UNREADABLE_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("statx:STATX_BAD_SYNC_AND_EMPTY_NAME", syscall(SYS_statx, AT_FDCWD, "", 0x6000, 0, scratch), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-statx.raw-differential STATX_BAD_SYNC_AND_EMPTY_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("statx:STATX_BAD_SYNC_AND_UNWRITABLE_STATX", syscall(SYS_statx, AT_FDCWD, "/dev/null", 0x6000, 0, (void *)1), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-statx.raw-differential STATX_BAD_SYNC_AND_UNWRITABLE_STATX pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("statx:INVALID_FD_FLAGS_AND_UNREADABLE_NAME", syscall(SYS_statx, AT_FDCWD, (const char *)1, 0x1, 0, scratch), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-statx.raw-differential INVALID_FD_FLAGS_AND_UNREADABLE_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("statx:INVALID_FD_FLAGS_AND_EMPTY_NAME", syscall(SYS_statx, AT_FDCWD, "", 0x1, 0, scratch), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-statx.raw-differential INVALID_FD_FLAGS_AND_EMPTY_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("statx:INVALID_FD_FLAGS_AND_UNWRITABLE_STATX", syscall(SYS_statx, AT_FDCWD, "/dev/null", 0x1, 0, (void *)1), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-statx.raw-differential INVALID_FD_FLAGS_AND_UNWRITABLE_STATX pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("statx:EMPTY_NAME_AND_UNWRITABLE_STATX", syscall(SYS_statx, AT_FDCWD, "", 0, 0, (void *)1), ENOENT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-statx.raw-differential EMPTY_NAME_AND_UNWRITABLE_STATX pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-statx.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-statx.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-socket.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("socket:INVALID_SOCKET_BITS", syscall(SYS_socket, AF_UNIX, SOCK_STREAM | 0x10, 0), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-socket.raw-differential INVALID_SOCKET_BITS pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("socket:INVALID_SOCKET_FAMILY", syscall(SYS_socket, 0x7fffffff, SOCK_STREAM, 0), EAFNOSUPPORT, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-socket.raw-differential INVALID_SOCKET_FAMILY pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("socket:INVALID_SOCKET_TYPE", syscall(SYS_socket, AF_UNIX, 15, 0), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-socket.raw-differential INVALID_SOCKET_TYPE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("socket:FULL_TABLE", syscall(SYS_socket, AF_UNIX, SOCK_STREAM, 0), EMFILE, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-socket.raw-differential FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("socket:INVALID_SOCKET_BITS_AND_INVALID_SOCKET_FAMILY", syscall(SYS_socket, 0x7fffffff, SOCK_STREAM | 0x10, 0), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-socket.raw-differential INVALID_SOCKET_BITS_AND_INVALID_SOCKET_FAMILY pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("socket:INVALID_SOCKET_BITS_AND_FULL_TABLE", syscall(SYS_socket, AF_UNIX, SOCK_STREAM | 0x10, 0), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-socket.raw-differential INVALID_SOCKET_BITS_AND_FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("socket:INVALID_SOCKET_FAMILY_AND_INVALID_SOCKET_TYPE", syscall(SYS_socket, 0x7fffffff, 15, 0), EAFNOSUPPORT, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-socket.raw-differential INVALID_SOCKET_FAMILY_AND_INVALID_SOCKET_TYPE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("socket:INVALID_SOCKET_FAMILY_AND_FULL_TABLE", syscall(SYS_socket, 0x7fffffff, SOCK_STREAM, 0), EAFNOSUPPORT, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-socket.raw-differential INVALID_SOCKET_FAMILY_AND_FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("socket:INVALID_SOCKET_TYPE_AND_FULL_TABLE", syscall(SYS_socket, AF_UNIX, 15, 0), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-socket.raw-differential INVALID_SOCKET_TYPE_AND_FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-socket.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-socket.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-socketpair.raw-differential");
    {
        int result_pair[2] = {-1, -1};
        if (prepare_fds(0)) return 1;
        errno = 0;
        const long rc = syscall(SYS_socketpair, AF_UNIX, SOCK_STREAM | 0x10, 0, result_pair);
        if (check_result("socketpair:INVALID_SOCKET_BITS", rc, EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-socketpair.raw-differential INVALID_SOCKET_BITS pass");
        if (restore_fds()) return 1;
        if (rc == 0 && close_pair(result_pair)) return 1;
    }
    {
        int result_pair[2] = {-1, -1};
        if (prepare_fds(1)) return 1;
        errno = 0;
        const long rc = syscall(SYS_socketpair, AF_UNIX, SOCK_STREAM, 0, result_pair);
        if (check_result("socketpair:FULL_TABLE", rc, EMFILE, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-socketpair.raw-differential FULL_TABLE pass");
        if (restore_fds()) return 1;
        if (rc == 0 && close_pair(result_pair)) return 1;
    }
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("socketpair:UNWRITABLE_SOCKET_PAIR", syscall(SYS_socketpair, AF_UNIX, SOCK_STREAM, 0, (void *)1), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-socketpair.raw-differential UNWRITABLE_SOCKET_PAIR pass");
    if (restore_fds()) return 1;
    {
        int result_pair[2] = {-1, -1};
        if (prepare_fds(0)) return 1;
        errno = 0;
        const long rc = syscall(SYS_socketpair, 0x7fffffff, SOCK_STREAM, 0, result_pair);
        if (check_result("socketpair:INVALID_SOCKET_FAMILY", rc, EAFNOSUPPORT, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-socketpair.raw-differential INVALID_SOCKET_FAMILY pass");
        if (restore_fds()) return 1;
        if (rc == 0 && close_pair(result_pair)) return 1;
    }
    {
        int result_pair[2] = {-1, -1};
        if (prepare_fds(0)) return 1;
        errno = 0;
        const long rc = syscall(SYS_socketpair, AF_UNIX, 15, 0, result_pair);
        if (check_result("socketpair:INVALID_SOCKET_TYPE", rc, EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-socketpair.raw-differential INVALID_SOCKET_TYPE pass");
        if (restore_fds()) return 1;
        if (rc == 0 && close_pair(result_pair)) return 1;
    }
    {
        int result_pair[2] = {-1, -1};
        if (prepare_fds(1)) return 1;
        errno = 0;
        const long rc = syscall(SYS_socketpair, AF_UNIX, SOCK_STREAM | 0x10, 0, result_pair);
        if (check_result("socketpair:INVALID_SOCKET_BITS_AND_FULL_TABLE", rc, EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-socketpair.raw-differential INVALID_SOCKET_BITS_AND_FULL_TABLE pass");
        if (restore_fds()) return 1;
        if (rc == 0 && close_pair(result_pair)) return 1;
    }
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("socketpair:INVALID_SOCKET_BITS_AND_UNWRITABLE_SOCKET_PAIR", syscall(SYS_socketpair, AF_UNIX, SOCK_STREAM | 0x10, 0, (void *)1), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-socketpair.raw-differential INVALID_SOCKET_BITS_AND_UNWRITABLE_SOCKET_PAIR pass");
    if (restore_fds()) return 1;
    {
        int result_pair[2] = {-1, -1};
        if (prepare_fds(0)) return 1;
        errno = 0;
        const long rc = syscall(SYS_socketpair, 0x7fffffff, SOCK_STREAM | 0x10, 0, result_pair);
        if (check_result("socketpair:INVALID_SOCKET_BITS_AND_INVALID_SOCKET_FAMILY", rc, EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-socketpair.raw-differential INVALID_SOCKET_BITS_AND_INVALID_SOCKET_FAMILY pass");
        if (restore_fds()) return 1;
        if (rc == 0 && close_pair(result_pair)) return 1;
    }
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("socketpair:FULL_TABLE_AND_UNWRITABLE_SOCKET_PAIR", syscall(SYS_socketpair, AF_UNIX, SOCK_STREAM, 0, (void *)1), EMFILE, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-socketpair.raw-differential FULL_TABLE_AND_UNWRITABLE_SOCKET_PAIR pass");
    if (restore_fds()) return 1;
    {
        int result_pair[2] = {-1, -1};
        if (prepare_fds(1)) return 1;
        errno = 0;
        const long rc = syscall(SYS_socketpair, 0x7fffffff, SOCK_STREAM, 0, result_pair);
        if (check_result("socketpair:FULL_TABLE_AND_INVALID_SOCKET_FAMILY", rc, EMFILE, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-socketpair.raw-differential FULL_TABLE_AND_INVALID_SOCKET_FAMILY pass");
        if (restore_fds()) return 1;
        if (rc == 0 && close_pair(result_pair)) return 1;
    }
    {
        int result_pair[2] = {-1, -1};
        if (prepare_fds(1)) return 1;
        errno = 0;
        const long rc = syscall(SYS_socketpair, AF_UNIX, 15, 0, result_pair);
        if (check_result("socketpair:FULL_TABLE_AND_INVALID_SOCKET_TYPE", rc, EMFILE, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-socketpair.raw-differential FULL_TABLE_AND_INVALID_SOCKET_TYPE pass");
        if (restore_fds()) return 1;
        if (rc == 0 && close_pair(result_pair)) return 1;
    }
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("socketpair:UNWRITABLE_SOCKET_PAIR_AND_INVALID_SOCKET_FAMILY", syscall(SYS_socketpair, 0x7fffffff, SOCK_STREAM, 0, (void *)1), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-socketpair.raw-differential UNWRITABLE_SOCKET_PAIR_AND_INVALID_SOCKET_FAMILY pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("socketpair:UNWRITABLE_SOCKET_PAIR_AND_INVALID_SOCKET_TYPE", syscall(SYS_socketpair, AF_UNIX, 15, 0, (void *)1), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-socketpair.raw-differential UNWRITABLE_SOCKET_PAIR_AND_INVALID_SOCKET_TYPE pass");
    if (restore_fds()) return 1;
    {
        int result_pair[2] = {-1, -1};
        if (prepare_fds(0)) return 1;
        errno = 0;
        const long rc = syscall(SYS_socketpair, 0x7fffffff, 15, 0, result_pair);
        if (check_result("socketpair:INVALID_SOCKET_FAMILY_AND_INVALID_SOCKET_TYPE", rc, EAFNOSUPPORT, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-socketpair.raw-differential INVALID_SOCKET_FAMILY_AND_INVALID_SOCKET_TYPE pass");
        if (restore_fds()) return 1;
        if (rc == 0 && close_pair(result_pair)) return 1;
    }
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-socketpair.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-socketpair.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-getresuid.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("getresuid:UNWRITABLE_RUID", syscall(SYS_getresuid, (void *)1, &ids[1], &ids[2]), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-getresuid.raw-differential UNWRITABLE_RUID pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("getresuid:UNWRITABLE_EUID", syscall(SYS_getresuid, &ids[0], (void *)1, &ids[2]), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-getresuid.raw-differential UNWRITABLE_EUID pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("getresuid:UNWRITABLE_SUID", syscall(SYS_getresuid, &ids[0], &ids[1], (void *)1), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-getresuid.raw-differential UNWRITABLE_SUID pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-getresuid.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-getresuid.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-getresgid.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("getresgid:UNWRITABLE_RGID", syscall(SYS_getresgid, (void *)1, &ids[1], &ids[2]), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-getresgid.raw-differential UNWRITABLE_RGID pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("getresgid:UNWRITABLE_EGID", syscall(SYS_getresgid, &ids[0], (void *)1, &ids[2]), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-getresgid.raw-differential UNWRITABLE_EGID pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("getresgid:UNWRITABLE_SGID", syscall(SYS_getresgid, &ids[0], &ids[1], (void *)1), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-getresgid.raw-differential UNWRITABLE_SGID pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-getresgid.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-getresgid.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-getgroups.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("getgroups:NEGATIVE_GROUP_COUNT", syscall(SYS_getgroups, -1, NULL), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-getgroups.raw-differential NEGATIVE_GROUP_COUNT pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-getgroups.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-getgroups.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-uname.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("uname:UNWRITABLE_UTSNAME", syscall(SYS_uname, (void *)1), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-uname.raw-differential UNWRITABLE_UTSNAME pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-uname.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-uname.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-sysinfo.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("sysinfo:UNWRITABLE_SYSINFO", syscall(SYS_sysinfo, (void *)1), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-sysinfo.raw-differential UNWRITABLE_SYSINFO pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-sysinfo.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-sysinfo.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-prlimit64.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("prlimit64:UNREADABLE_NEW_RLIMIT", syscall(SYS_prlimit64, 0, RLIMIT_CPU, (void *)1, NULL), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-prlimit64.raw-differential UNREADABLE_NEW_RLIMIT pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("prlimit64:MISSING_PID", syscall(SYS_prlimit64, 0x7fffffff, RLIMIT_CPU, NULL, NULL), ESRCH, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-prlimit64.raw-differential MISSING_PID pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("prlimit64:INVALID_RESOURCE", syscall(SYS_prlimit64, 0, 0x7fffffff, NULL, NULL), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-prlimit64.raw-differential INVALID_RESOURCE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("prlimit64:UNWRITABLE_OLD_RLIMIT", syscall(SYS_prlimit64, 0, RLIMIT_CPU, NULL, (void *)1), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-prlimit64.raw-differential UNWRITABLE_OLD_RLIMIT pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("prlimit64:UNREADABLE_NEW_RLIMIT_AND_MISSING_PID", syscall(SYS_prlimit64, 0x7fffffff, RLIMIT_CPU, (void *)1, NULL), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-prlimit64.raw-differential UNREADABLE_NEW_RLIMIT_AND_MISSING_PID pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("prlimit64:UNREADABLE_NEW_RLIMIT_AND_INVALID_RESOURCE", syscall(SYS_prlimit64, 0, 0x7fffffff, (void *)1, NULL), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-prlimit64.raw-differential UNREADABLE_NEW_RLIMIT_AND_INVALID_RESOURCE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("prlimit64:MISSING_PID_AND_INVALID_RESOURCE", syscall(SYS_prlimit64, 0x7fffffff, 0x7fffffff, NULL, NULL), ESRCH, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-prlimit64.raw-differential MISSING_PID_AND_INVALID_RESOURCE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("prlimit64:MISSING_PID_AND_UNWRITABLE_OLD_RLIMIT", syscall(SYS_prlimit64, 0x7fffffff, RLIMIT_CPU, NULL, (void *)1), ESRCH, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-prlimit64.raw-differential MISSING_PID_AND_UNWRITABLE_OLD_RLIMIT pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("prlimit64:INVALID_RESOURCE_AND_UNWRITABLE_OLD_RLIMIT", syscall(SYS_prlimit64, 0, 0x7fffffff, NULL, (void *)1), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-prlimit64.raw-differential INVALID_RESOURCE_AND_UNWRITABLE_OLD_RLIMIT pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-prlimit64.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-prlimit64.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-getrlimit.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("getrlimit:INVALID_RESOURCE", syscall(SYS_getrlimit, 0x7fffffff, scratch), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-getrlimit.raw-differential INVALID_RESOURCE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("getrlimit:UNWRITABLE_RLIMIT", syscall(SYS_getrlimit, RLIMIT_CPU, (void *)1), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-getrlimit.raw-differential UNWRITABLE_RLIMIT pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("getrlimit:INVALID_RESOURCE_AND_UNWRITABLE_RLIMIT", syscall(SYS_getrlimit, 0x7fffffff, (void *)1), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-getrlimit.raw-differential INVALID_RESOURCE_AND_UNWRITABLE_RLIMIT pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-getrlimit.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-getrlimit.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-getrusage.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("getrusage:INVALID_WHO", syscall(SYS_getrusage, 9, scratch), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-getrusage.raw-differential INVALID_WHO pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("getrusage:UNWRITABLE_USAGE", syscall(SYS_getrusage, 0, (void *)1), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-getrusage.raw-differential UNWRITABLE_USAGE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("getrusage:INVALID_WHO_AND_UNWRITABLE_USAGE", syscall(SYS_getrusage, 9, (void *)1), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-getrusage.raw-differential INVALID_WHO_AND_UNWRITABLE_USAGE pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-getrusage.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-getrusage.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-getitimer.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("getitimer:INVALID_ITIMER", syscall(SYS_getitimer, 3, scratch), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-getitimer.raw-differential INVALID_ITIMER pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("getitimer:UNWRITABLE_ITIMER", syscall(SYS_getitimer, 0, (void *)1), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-getitimer.raw-differential UNWRITABLE_ITIMER pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("getitimer:INVALID_ITIMER_AND_UNWRITABLE_ITIMER", syscall(SYS_getitimer, 3, (void *)1), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-getitimer.raw-differential INVALID_ITIMER_AND_UNWRITABLE_ITIMER pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-getitimer.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-getitimer.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-setitimer.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("setitimer:UNREADABLE_ITIMER", syscall(SYS_setitimer, 0, (void *)1, NULL), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-setitimer.raw-differential UNREADABLE_ITIMER pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("setitimer:INVALID_ITIMER_VALUE", syscall(SYS_setitimer, 0, negative_time, NULL), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-setitimer.raw-differential INVALID_ITIMER_VALUE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("setitimer:INVALID_ITIMER", syscall(SYS_setitimer, 3, zero_time, NULL), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-setitimer.raw-differential INVALID_ITIMER pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("setitimer:UNWRITABLE_OLD_ITIMER", syscall(SYS_setitimer, 0, zero_time, (void *)1), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-setitimer.raw-differential UNWRITABLE_OLD_ITIMER pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("setitimer:UNREADABLE_ITIMER_AND_INVALID_ITIMER", syscall(SYS_setitimer, 3, (void *)1, NULL), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-setitimer.raw-differential UNREADABLE_ITIMER_AND_INVALID_ITIMER pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("setitimer:INVALID_ITIMER_VALUE_AND_UNWRITABLE_OLD_ITIMER", syscall(SYS_setitimer, 0, negative_time, (void *)1), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-setitimer.raw-differential INVALID_ITIMER_VALUE_AND_UNWRITABLE_OLD_ITIMER pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("setitimer:INVALID_ITIMER_AND_UNWRITABLE_OLD_ITIMER", syscall(SYS_setitimer, 3, zero_time, (void *)1), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-setitimer.raw-differential INVALID_ITIMER_AND_UNWRITABLE_OLD_ITIMER pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-setitimer.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-setitimer.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-gettimeofday.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("gettimeofday:UNWRITABLE_TIMEVAL", syscall(SYS_gettimeofday, (void *)1, NULL), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-gettimeofday.raw-differential UNWRITABLE_TIMEVAL pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("gettimeofday:UNWRITABLE_TIMEZONE", syscall(SYS_gettimeofday, NULL, (void *)1), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-gettimeofday.raw-differential UNWRITABLE_TIMEZONE pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-gettimeofday.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-gettimeofday.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-times.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("times:UNWRITABLE_TMS", syscall(SYS_times, (void *)1), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-times.raw-differential UNWRITABLE_TMS pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-times.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-times.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-timer_gettime.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("timer_gettime:MISSING_TIMER", syscall(SYS_timer_gettime, -1, scratch), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-timer_gettime.raw-differential MISSING_TIMER pass");
    if (restore_fds()) return 1;
    {
        int timer_id;
        if (syscall(SYS_timer_create, 1, NULL, &timer_id)) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("timer_gettime:UNWRITABLE_TIMER_SETTING", syscall(SYS_timer_gettime, timer_id, (void *)1), EFAULT, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-timer_gettime.raw-differential UNWRITABLE_TIMER_SETTING pass");
        if (restore_fds()) return 1;
        if (syscall(SYS_timer_delete, timer_id)) return 1;
    }
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("timer_gettime:MISSING_TIMER_AND_UNWRITABLE_TIMER_SETTING", syscall(SYS_timer_gettime, -1, (void *)1), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-timer_gettime.raw-differential MISSING_TIMER_AND_UNWRITABLE_TIMER_SETTING pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-timer_gettime.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-timer_gettime.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-timer_getoverrun.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("timer_getoverrun:MISSING_TIMER", syscall(SYS_timer_getoverrun, -1), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-timer_getoverrun.raw-differential MISSING_TIMER pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-timer_getoverrun.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-timer_getoverrun.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-timer_delete.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("timer_delete:MISSING_TIMER", syscall(SYS_timer_delete, -1), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-timer_delete.raw-differential MISSING_TIMER pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-timer_delete.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-timer_delete.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-clock_gettime.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("clock_gettime:INVALID_CLOCK", syscall(SYS_clock_gettime, 0x7fffffff, scratch), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-clock_gettime.raw-differential INVALID_CLOCK pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("clock_gettime:UNWRITABLE_RESOLUTION", syscall(SYS_clock_gettime, 1, (void *)1), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-clock_gettime.raw-differential UNWRITABLE_RESOLUTION pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("clock_gettime:INVALID_CLOCK_AND_UNWRITABLE_RESOLUTION", syscall(SYS_clock_gettime, 0x7fffffff, (void *)1), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-clock_gettime.raw-differential INVALID_CLOCK_AND_UNWRITABLE_RESOLUTION pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-clock_gettime.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-clock_gettime.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-clock_getres.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("clock_getres:INVALID_CLOCK", syscall(SYS_clock_getres, 0x7fffffff, scratch), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-clock_getres.raw-differential INVALID_CLOCK pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("clock_getres:UNWRITABLE_RESOLUTION", syscall(SYS_clock_getres, 1, (void *)1), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-clock_getres.raw-differential UNWRITABLE_RESOLUTION pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("clock_getres:INVALID_CLOCK_AND_UNWRITABLE_RESOLUTION", syscall(SYS_clock_getres, 0x7fffffff, (void *)1), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-clock_getres.raw-differential INVALID_CLOCK_AND_UNWRITABLE_RESOLUTION pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-clock_getres.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-clock_getres.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-getrandom.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("getrandom:INVALID_FD_FLAGS", syscall(SYS_getrandom, scratch, 1UL, 4 | 0x8), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-getrandom.raw-differential INVALID_FD_FLAGS pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("getrandom:CONFLICTING_RANDOM_FLAGS", syscall(SYS_getrandom, scratch, 1UL, 0x6), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-getrandom.raw-differential CONFLICTING_RANDOM_FLAGS pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("getrandom:UNWRITABLE_RANDOM", syscall(SYS_getrandom, (void *)1, 1UL, 4), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-getrandom.raw-differential UNWRITABLE_RANDOM pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("getrandom:INVALID_FD_FLAGS_AND_UNWRITABLE_RANDOM", syscall(SYS_getrandom, (void *)1, 1UL, 4 | 0x8), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-getrandom.raw-differential INVALID_FD_FLAGS_AND_UNWRITABLE_RANDOM pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("getrandom:CONFLICTING_RANDOM_FLAGS_AND_UNWRITABLE_RANDOM", syscall(SYS_getrandom, (void *)1, 1UL, 0x6), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-getrandom.raw-differential CONFLICTING_RANDOM_FLAGS_AND_UNWRITABLE_RANDOM pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-getrandom.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-getrandom.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-rt_sigaction.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("rt_sigaction:WRONG_SIGSET_SIZE", syscall(SYS_rt_sigaction, SIGUSR1, NULL, NULL, 9), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-rt_sigaction.raw-differential WRONG_SIGSET_SIZE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("rt_sigaction:UNREADABLE_ACTION", syscall(SYS_rt_sigaction, SIGUSR1, (void *)1, NULL, 8), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-rt_sigaction.raw-differential UNREADABLE_ACTION pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("rt_sigaction:INVALID_SIGNAL", syscall(SYS_rt_sigaction, 0, NULL, NULL, 8), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-rt_sigaction.raw-differential INVALID_SIGNAL pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("rt_sigaction:UNWRITABLE_ACTION", syscall(SYS_rt_sigaction, SIGUSR1, NULL, (void *)1, 8), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-rt_sigaction.raw-differential UNWRITABLE_ACTION pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("rt_sigaction:WRONG_SIGSET_SIZE_AND_UNREADABLE_ACTION", syscall(SYS_rt_sigaction, SIGUSR1, (void *)1, NULL, 9), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-rt_sigaction.raw-differential WRONG_SIGSET_SIZE_AND_UNREADABLE_ACTION pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("rt_sigaction:WRONG_SIGSET_SIZE_AND_UNWRITABLE_ACTION", syscall(SYS_rt_sigaction, SIGUSR1, NULL, (void *)1, 9), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-rt_sigaction.raw-differential WRONG_SIGSET_SIZE_AND_UNWRITABLE_ACTION pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("rt_sigaction:UNREADABLE_ACTION_AND_INVALID_SIGNAL", syscall(SYS_rt_sigaction, 0, (void *)1, NULL, 8), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-rt_sigaction.raw-differential UNREADABLE_ACTION_AND_INVALID_SIGNAL pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("rt_sigaction:INVALID_SIGNAL_AND_UNWRITABLE_ACTION", syscall(SYS_rt_sigaction, 0, NULL, (void *)1, 8), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-rt_sigaction.raw-differential INVALID_SIGNAL_AND_UNWRITABLE_ACTION pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-rt_sigaction.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-rt_sigaction.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-rt_sigprocmask.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("rt_sigprocmask:WRONG_SIGSET_SIZE", syscall(SYS_rt_sigprocmask, SIG_BLOCK, &empty_sigset, NULL, 9), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-rt_sigprocmask.raw-differential WRONG_SIGSET_SIZE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("rt_sigprocmask:UNREADABLE_NEW_SIGSET", syscall(SYS_rt_sigprocmask, SIG_BLOCK, (void *)1, NULL, 8), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-rt_sigprocmask.raw-differential UNREADABLE_NEW_SIGSET pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("rt_sigprocmask:INVALID_SIGMASK_OPERATION", syscall(SYS_rt_sigprocmask, 3, &empty_sigset, NULL, 8), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-rt_sigprocmask.raw-differential INVALID_SIGMASK_OPERATION pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("rt_sigprocmask:UNWRITABLE_OLD_SIGSET", syscall(SYS_rt_sigprocmask, SIG_BLOCK, &empty_sigset, (void *)1, 8), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-rt_sigprocmask.raw-differential UNWRITABLE_OLD_SIGSET pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("rt_sigprocmask:WRONG_SIGSET_SIZE_AND_UNREADABLE_NEW_SIGSET", syscall(SYS_rt_sigprocmask, SIG_BLOCK, (void *)1, NULL, 9), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-rt_sigprocmask.raw-differential WRONG_SIGSET_SIZE_AND_UNREADABLE_NEW_SIGSET pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("rt_sigprocmask:WRONG_SIGSET_SIZE_AND_UNWRITABLE_OLD_SIGSET", syscall(SYS_rt_sigprocmask, SIG_BLOCK, &empty_sigset, (void *)1, 9), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-rt_sigprocmask.raw-differential WRONG_SIGSET_SIZE_AND_UNWRITABLE_OLD_SIGSET pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("rt_sigprocmask:UNREADABLE_NEW_SIGSET_AND_INVALID_SIGMASK_OPERATION", syscall(SYS_rt_sigprocmask, 3, (void *)1, NULL, 8), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-rt_sigprocmask.raw-differential UNREADABLE_NEW_SIGSET_AND_INVALID_SIGMASK_OPERATION pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("rt_sigprocmask:INVALID_SIGMASK_OPERATION_AND_UNWRITABLE_OLD_SIGSET", syscall(SYS_rt_sigprocmask, 3, &empty_sigset, (void *)1, 8), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-rt_sigprocmask.raw-differential INVALID_SIGMASK_OPERATION_AND_UNWRITABLE_OLD_SIGSET pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-rt_sigprocmask.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-rt_sigprocmask.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-rt_sigpending.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("rt_sigpending:OVERSIZE_OUTPUT_MASK", syscall(SYS_rt_sigpending, scratch, 9), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-rt_sigpending.raw-differential OVERSIZE_OUTPUT_MASK pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("rt_sigpending:UNWRITABLE_MASK", syscall(SYS_rt_sigpending, (void *)1, 8), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-rt_sigpending.raw-differential UNWRITABLE_MASK pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("rt_sigpending:OVERSIZE_OUTPUT_MASK_AND_UNWRITABLE_MASK", syscall(SYS_rt_sigpending, (void *)1, 9), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-rt_sigpending.raw-differential OVERSIZE_OUTPUT_MASK_AND_UNWRITABLE_MASK pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-rt_sigpending.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-rt_sigpending.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-rt_sigtimedwait.raw-differential");
    {
        struct wait_signal_state wait_signal;
        if (prepare_wait_signal(&wait_signal)) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("rt_sigtimedwait:WRONG_SIGSET_SIZE", syscall(SYS_rt_sigtimedwait, &wait_sigset, NULL, zero_time, 9), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-rt_sigtimedwait.raw-differential WRONG_SIGSET_SIZE pass");
        if (restore_fds()) return 1;
        if (restore_wait_signal(&wait_signal)) return 1;
    }
    {
        struct wait_signal_state wait_signal;
        if (prepare_wait_signal(&wait_signal)) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("rt_sigtimedwait:UNREADABLE_WAIT_SIGSET", syscall(SYS_rt_sigtimedwait, (void *)1, NULL, zero_time, 8), EFAULT, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-rt_sigtimedwait.raw-differential UNREADABLE_WAIT_SIGSET pass");
        if (restore_fds()) return 1;
        if (restore_wait_signal(&wait_signal)) return 1;
    }
    {
        struct wait_signal_state wait_signal;
        if (prepare_wait_signal(&wait_signal)) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("rt_sigtimedwait:UNREADABLE_WAIT_TIMEOUT", syscall(SYS_rt_sigtimedwait, &wait_sigset, NULL, (void *)1, 8), EFAULT, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-rt_sigtimedwait.raw-differential UNREADABLE_WAIT_TIMEOUT pass");
        if (restore_fds()) return 1;
        if (restore_wait_signal(&wait_signal)) return 1;
    }
    {
        struct wait_signal_state wait_signal;
        if (prepare_wait_signal(&wait_signal)) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("rt_sigtimedwait:INVALID_WAIT_TIMEOUT", syscall(SYS_rt_sigtimedwait, &wait_sigset, NULL, invalid_nsec, 8), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-rt_sigtimedwait.raw-differential INVALID_WAIT_TIMEOUT pass");
        if (restore_fds()) return 1;
        if (restore_wait_signal(&wait_signal)) return 1;
    }
    {
        struct wait_signal_state wait_signal;
        if (prepare_wait_signal(&wait_signal)) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("rt_sigtimedwait:WRONG_SIGSET_SIZE_AND_UNREADABLE_WAIT_SIGSET", syscall(SYS_rt_sigtimedwait, (void *)1, NULL, zero_time, 9), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-rt_sigtimedwait.raw-differential WRONG_SIGSET_SIZE_AND_UNREADABLE_WAIT_SIGSET pass");
        if (restore_fds()) return 1;
        if (restore_wait_signal(&wait_signal)) return 1;
    }
    {
        struct wait_signal_state wait_signal;
        if (prepare_wait_signal(&wait_signal)) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("rt_sigtimedwait:WRONG_SIGSET_SIZE_AND_UNREADABLE_WAIT_TIMEOUT", syscall(SYS_rt_sigtimedwait, &wait_sigset, NULL, (void *)1, 9), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-rt_sigtimedwait.raw-differential WRONG_SIGSET_SIZE_AND_UNREADABLE_WAIT_TIMEOUT pass");
        if (restore_fds()) return 1;
        if (restore_wait_signal(&wait_signal)) return 1;
    }
    {
        struct wait_signal_state wait_signal;
        if (prepare_wait_signal(&wait_signal)) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("rt_sigtimedwait:UNREADABLE_WAIT_SIGSET_AND_INVALID_WAIT_TIMEOUT", syscall(SYS_rt_sigtimedwait, (void *)1, NULL, invalid_nsec, 8), EFAULT, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-rt_sigtimedwait.raw-differential UNREADABLE_WAIT_SIGSET_AND_INVALID_WAIT_TIMEOUT pass");
        if (restore_fds()) return 1;
        if (restore_wait_signal(&wait_signal)) return 1;
    }
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-rt_sigtimedwait.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-rt_sigtimedwait.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-sigaltstack.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("sigaltstack:UNREADABLE_ALTSTACK", syscall(SYS_sigaltstack, (void *)1, NULL), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-sigaltstack.raw-differential UNREADABLE_ALTSTACK pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("sigaltstack:INVALID_ALTSTACK_FLAGS", syscall(SYS_sigaltstack, &invalid_altstack, NULL), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-sigaltstack.raw-differential INVALID_ALTSTACK_FLAGS pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("sigaltstack:TINY_ALTSTACK", syscall(SYS_sigaltstack, &small_altstack, NULL), ENOMEM, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-sigaltstack.raw-differential TINY_ALTSTACK pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("sigaltstack:UNWRITABLE_ALTSTACK", syscall(SYS_sigaltstack, NULL, (void *)1), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-sigaltstack.raw-differential UNWRITABLE_ALTSTACK pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("sigaltstack:INVALID_ALTSTACK_FLAGS_AND_UNWRITABLE_ALTSTACK", syscall(SYS_sigaltstack, &invalid_altstack, (void *)1), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-sigaltstack.raw-differential INVALID_ALTSTACK_FLAGS_AND_UNWRITABLE_ALTSTACK pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("sigaltstack:TINY_ALTSTACK_AND_UNWRITABLE_ALTSTACK", syscall(SYS_sigaltstack, &small_altstack, (void *)1), ENOMEM, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-sigaltstack.raw-differential TINY_ALTSTACK_AND_UNWRITABLE_ALTSTACK pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-sigaltstack.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-sigaltstack.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-poll.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("poll:UNREADABLE_POLLFDS", syscall(SYS_poll, (void *)1, 1, 0), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-poll.raw-differential UNREADABLE_POLLFDS pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-poll.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-poll.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-ppoll.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("ppoll:UNREADABLE_POLL_TIMEOUT", syscall(SYS_ppoll, &ignored_pollfd, 1, (void *)1, NULL, 8), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-ppoll.raw-differential UNREADABLE_POLL_TIMEOUT pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("ppoll:INVALID_POLL_TIMEOUT", syscall(SYS_ppoll, &ignored_pollfd, 1, invalid_nsec, NULL, 8), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-ppoll.raw-differential INVALID_POLL_TIMEOUT pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("ppoll:WRONG_SIGSET_SIZE", syscall(SYS_ppoll, &ignored_pollfd, 1, immediate_timeout, &empty_sigset, 9), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-ppoll.raw-differential WRONG_SIGSET_SIZE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("ppoll:UNREADABLE_POLL_SIGSET", syscall(SYS_ppoll, &ignored_pollfd, 1, immediate_timeout, (void *)1, 8), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-ppoll.raw-differential UNREADABLE_POLL_SIGSET pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("ppoll:UNREADABLE_POLLFDS", syscall(SYS_ppoll, (void *)1, 1, immediate_timeout, NULL, 8), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-ppoll.raw-differential UNREADABLE_POLLFDS pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("ppoll:UNREADABLE_POLL_TIMEOUT_AND_WRONG_SIGSET_SIZE", syscall(SYS_ppoll, &ignored_pollfd, 1, (void *)1, &empty_sigset, 9), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-ppoll.raw-differential UNREADABLE_POLL_TIMEOUT_AND_WRONG_SIGSET_SIZE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("ppoll:INVALID_POLL_TIMEOUT_AND_UNREADABLE_POLL_SIGSET", syscall(SYS_ppoll, &ignored_pollfd, 1, invalid_nsec, (void *)1, 8), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-ppoll.raw-differential INVALID_POLL_TIMEOUT_AND_UNREADABLE_POLL_SIGSET pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("ppoll:INVALID_POLL_TIMEOUT_AND_UNREADABLE_POLLFDS", syscall(SYS_ppoll, (void *)1, 1, invalid_nsec, NULL, 8), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-ppoll.raw-differential INVALID_POLL_TIMEOUT_AND_UNREADABLE_POLLFDS pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("ppoll:WRONG_SIGSET_SIZE_AND_UNREADABLE_POLL_SIGSET", syscall(SYS_ppoll, &ignored_pollfd, 1, immediate_timeout, (void *)1, 9), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-ppoll.raw-differential WRONG_SIGSET_SIZE_AND_UNREADABLE_POLL_SIGSET pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("ppoll:WRONG_SIGSET_SIZE_AND_UNREADABLE_POLLFDS", syscall(SYS_ppoll, (void *)1, 1, immediate_timeout, &empty_sigset, 9), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-ppoll.raw-differential WRONG_SIGSET_SIZE_AND_UNREADABLE_POLLFDS pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-ppoll.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-ppoll.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-epoll_create.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("epoll_create:NONPOSITIVE_EPOLL_SIZE", syscall(SYS_epoll_create, 0), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-epoll_create.raw-differential NONPOSITIVE_EPOLL_SIZE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("epoll_create:FULL_TABLE", syscall(SYS_epoll_create, 1), EMFILE, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-epoll_create.raw-differential FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("epoll_create:NONPOSITIVE_EPOLL_SIZE_AND_FULL_TABLE", syscall(SYS_epoll_create, 0), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-epoll_create.raw-differential NONPOSITIVE_EPOLL_SIZE_AND_FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-epoll_create.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-epoll_create.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-epoll_create1.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("epoll_create1:INVALID_FD_FLAGS", syscall(SYS_epoll_create1, 0x1), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-epoll_create1.raw-differential INVALID_FD_FLAGS pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("epoll_create1:FULL_TABLE", syscall(SYS_epoll_create1, 0), EMFILE, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-epoll_create1.raw-differential FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("epoll_create1:INVALID_FD_FLAGS_AND_FULL_TABLE", syscall(SYS_epoll_create1, 0x1), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-epoll_create1.raw-differential INVALID_FD_FLAGS_AND_FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-epoll_create1.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-epoll_create1.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-open.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("open:CREATE_DIRECTORY", syscall(SYS_open, "/dev/null", 0x10040, 0), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-open.raw-differential CREATE_DIRECTORY pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("open:FULL_TABLE", syscall(SYS_open, "/dev/null", 0, 0), EMFILE, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-open.raw-differential FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("open:UNREADABLE_NAME", syscall(SYS_open, (const char *)1, 0, 0), EFAULT, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-open.raw-differential UNREADABLE_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("open:EMPTY_NAME", syscall(SYS_open, "", 0, 0), ENOENT, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-open.raw-differential EMPTY_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("open:CREATE_DIRECTORY_AND_FULL_TABLE", syscall(SYS_open, "/dev/null", 0x10040, 0), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-open.raw-differential CREATE_DIRECTORY_AND_FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("open:CREATE_DIRECTORY_AND_UNREADABLE_NAME", syscall(SYS_open, (const char *)1, 0x10040, 0), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-open.raw-differential CREATE_DIRECTORY_AND_UNREADABLE_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("open:CREATE_DIRECTORY_AND_EMPTY_NAME", syscall(SYS_open, "", 0x10040, 0), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-open.raw-differential CREATE_DIRECTORY_AND_EMPTY_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("open:FULL_TABLE_AND_UNREADABLE_NAME", syscall(SYS_open, (const char *)1, 0, 0), EMFILE, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-open.raw-differential FULL_TABLE_AND_UNREADABLE_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("open:FULL_TABLE_AND_EMPTY_NAME", syscall(SYS_open, "", 0, 0), EMFILE, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-open.raw-differential FULL_TABLE_AND_EMPTY_NAME pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-open.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-open.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-openat.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("openat:CREATE_DIRECTORY", syscall(SYS_openat, AT_FDCWD, "/dev/null", 0x10040, 0), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-openat.raw-differential CREATE_DIRECTORY pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("openat:FULL_TABLE", syscall(SYS_openat, AT_FDCWD, "/dev/null", 0, 0), EMFILE, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-openat.raw-differential FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("openat:UNREADABLE_NAME", syscall(SYS_openat, AT_FDCWD, (const char *)1, 0, 0), EFAULT, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-openat.raw-differential UNREADABLE_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("openat:EMPTY_NAME", syscall(SYS_openat, AT_FDCWD, "", 0, 0), ENOENT, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-openat.raw-differential EMPTY_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("openat:CREATE_DIRECTORY_AND_FULL_TABLE", syscall(SYS_openat, AT_FDCWD, "/dev/null", 0x10040, 0), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-openat.raw-differential CREATE_DIRECTORY_AND_FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("openat:CREATE_DIRECTORY_AND_UNREADABLE_NAME", syscall(SYS_openat, AT_FDCWD, (const char *)1, 0x10040, 0), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-openat.raw-differential CREATE_DIRECTORY_AND_UNREADABLE_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("openat:CREATE_DIRECTORY_AND_EMPTY_NAME", syscall(SYS_openat, AT_FDCWD, "", 0x10040, 0), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-openat.raw-differential CREATE_DIRECTORY_AND_EMPTY_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("openat:FULL_TABLE_AND_UNREADABLE_NAME", syscall(SYS_openat, AT_FDCWD, (const char *)1, 0, 0), EMFILE, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-openat.raw-differential FULL_TABLE_AND_UNREADABLE_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("openat:FULL_TABLE_AND_EMPTY_NAME", syscall(SYS_openat, AT_FDCWD, "", 0, 0), EMFILE, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-openat.raw-differential FULL_TABLE_AND_EMPTY_NAME pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-openat.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-openat.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-close.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("close:MISSING_FD", syscall(SYS_close, -1), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-close.raw-differential MISSING_FD pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-close.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-close.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-dup.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("dup:MISSING_SOURCE_FD", syscall(SYS_dup, -1), EBADF, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-dup.raw-differential MISSING_SOURCE_FD pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("dup:FULL_TABLE", syscall(SYS_dup, STDOUT_FILENO), EMFILE, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-dup.raw-differential FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("dup:MISSING_SOURCE_FD_AND_FULL_TABLE", syscall(SYS_dup, -1), EBADF, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-dup.raw-differential MISSING_SOURCE_FD_AND_FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-dup.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-dup.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-dup3.raw-differential");
    {
        int dup_target = dup(STDOUT_FILENO);
        if (dup_target < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("dup3:INVALID_FD_FLAGS", syscall(SYS_dup3, STDOUT_FILENO, dup_target, 0x1), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-dup3.raw-differential INVALID_FD_FLAGS pass");
        if (restore_fds()) return 1;
        if (close(dup_target)) return 1;
    }
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("dup3:SAME_DUP_FD", syscall(SYS_dup3, STDOUT_FILENO, STDOUT_FILENO, 0), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-dup3.raw-differential SAME_DUP_FD pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("dup3:INVALID_NEW_FD", syscall(SYS_dup3, STDOUT_FILENO, -1, 0), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-dup3.raw-differential INVALID_NEW_FD pass");
    if (restore_fds()) return 1;
    {
        int dup_target = dup(STDOUT_FILENO);
        if (dup_target < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("dup3:MISSING_SOURCE_FD", syscall(SYS_dup3, -1, dup_target, 0), EBADF, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-dup3.raw-differential MISSING_SOURCE_FD pass");
        if (restore_fds()) return 1;
        if (close(dup_target)) return 1;
    }
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("dup3:INVALID_FD_FLAGS_AND_INVALID_NEW_FD", syscall(SYS_dup3, STDOUT_FILENO, -1, 0x1), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-dup3.raw-differential INVALID_FD_FLAGS_AND_INVALID_NEW_FD pass");
    if (restore_fds()) return 1;
    {
        int dup_target = dup(STDOUT_FILENO);
        if (dup_target < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("dup3:INVALID_FD_FLAGS_AND_MISSING_SOURCE_FD", syscall(SYS_dup3, -1, dup_target, 0x1), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-dup3.raw-differential INVALID_FD_FLAGS_AND_MISSING_SOURCE_FD pass");
        if (restore_fds()) return 1;
        if (close(dup_target)) return 1;
    }
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-dup3.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-dup3.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-fcntl.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("fcntl:MISSING_FD", syscall(SYS_fcntl, -1, F_GETFD, 0UL), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-fcntl.raw-differential MISSING_FD pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("fcntl:UNSUPPORTED_FCNTL_CMD", syscall(SYS_fcntl, STDOUT_FILENO, 0x7fffffff, 0UL), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-fcntl.raw-differential UNSUPPORTED_FCNTL_CMD pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("fcntl:MISSING_FD_AND_UNSUPPORTED_FCNTL_CMD", syscall(SYS_fcntl, -1, 0x7fffffff, 0UL), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-fcntl.raw-differential MISSING_FD_AND_UNSUPPORTED_FCNTL_CMD pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-fcntl.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-fcntl.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-fchdir.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("fchdir:MISSING_FD", syscall(SYS_fchdir, -1), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-fchdir.raw-differential MISSING_FD pass");
    if (restore_fds()) return 1;
    {
        int control_fd = open("/dev/null", O_RDONLY | O_CLOEXEC);
        if (control_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("fchdir:NOT_DIR_FD", syscall(SYS_fchdir, control_fd), ENOTDIR, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-fchdir.raw-differential NOT_DIR_FD pass");
        if (restore_fds()) return 1;
        if (close(control_fd)) return 1;
    }
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-fchdir.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-fchdir.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-getdents.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("getdents:MISSING_FD", syscall(SYS_getdents, -1, scratch, sizeof(scratch)), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-getdents.raw-differential MISSING_FD pass");
    if (restore_fds()) return 1;
    {
        int control_fd = open("/dev/null", O_RDONLY | O_CLOEXEC);
        if (control_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("getdents:NOT_DIR_FD", syscall(SYS_getdents, control_fd, scratch, sizeof(scratch)), ENOTDIR, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-getdents.raw-differential NOT_DIR_FD pass");
        if (restore_fds()) return 1;
        if (close(control_fd)) return 1;
    }
    {
        int directory_fd = open(".", O_RDONLY | O_DIRECTORY | O_CLOEXEC);
        if (directory_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("getdents:SHORT_DIRENT_BUFFER", syscall(SYS_getdents, directory_fd, scratch, 1), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-getdents.raw-differential SHORT_DIRENT_BUFFER pass");
        if (restore_fds()) return 1;
        if (close(directory_fd)) return 1;
    }
    {
        int directory_fd = open(".", O_RDONLY | O_DIRECTORY | O_CLOEXEC);
        if (directory_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("getdents:UNWRITABLE_DIRENT", syscall(SYS_getdents, directory_fd, (void *)1, sizeof(scratch)), EFAULT, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-getdents.raw-differential UNWRITABLE_DIRENT pass");
        if (restore_fds()) return 1;
        if (close(directory_fd)) return 1;
    }
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("getdents:MISSING_FD_AND_SHORT_DIRENT_BUFFER", syscall(SYS_getdents, -1, scratch, 1), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-getdents.raw-differential MISSING_FD_AND_SHORT_DIRENT_BUFFER pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("getdents:MISSING_FD_AND_UNWRITABLE_DIRENT", syscall(SYS_getdents, -1, (void *)1, sizeof(scratch)), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-getdents.raw-differential MISSING_FD_AND_UNWRITABLE_DIRENT pass");
    if (restore_fds()) return 1;
    {
        int control_fd = open("/dev/null", O_RDONLY | O_CLOEXEC);
        if (control_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("getdents:NOT_DIR_FD_AND_SHORT_DIRENT_BUFFER", syscall(SYS_getdents, control_fd, scratch, 1), ENOTDIR, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-getdents.raw-differential NOT_DIR_FD_AND_SHORT_DIRENT_BUFFER pass");
        if (restore_fds()) return 1;
        if (close(control_fd)) return 1;
    }
    {
        int control_fd = open("/dev/null", O_RDONLY | O_CLOEXEC);
        if (control_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("getdents:NOT_DIR_FD_AND_UNWRITABLE_DIRENT", syscall(SYS_getdents, control_fd, (void *)1, sizeof(scratch)), ENOTDIR, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-getdents.raw-differential NOT_DIR_FD_AND_UNWRITABLE_DIRENT pass");
        if (restore_fds()) return 1;
        if (close(control_fd)) return 1;
    }
    {
        int directory_fd = open(".", O_RDONLY | O_DIRECTORY | O_CLOEXEC);
        if (directory_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("getdents:SHORT_DIRENT_BUFFER_AND_UNWRITABLE_DIRENT", syscall(SYS_getdents, directory_fd, (void *)1, 1), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-getdents.raw-differential SHORT_DIRENT_BUFFER_AND_UNWRITABLE_DIRENT pass");
        if (restore_fds()) return 1;
        if (close(directory_fd)) return 1;
    }
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-getdents.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-getdents.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-getdents64.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("getdents64:MISSING_FD", syscall(SYS_getdents64, -1, scratch, sizeof(scratch)), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-getdents64.raw-differential MISSING_FD pass");
    if (restore_fds()) return 1;
    {
        int control_fd = open("/dev/null", O_RDONLY | O_CLOEXEC);
        if (control_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("getdents64:NOT_DIR_FD", syscall(SYS_getdents64, control_fd, scratch, sizeof(scratch)), ENOTDIR, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-getdents64.raw-differential NOT_DIR_FD pass");
        if (restore_fds()) return 1;
        if (close(control_fd)) return 1;
    }
    {
        int directory_fd = open(".", O_RDONLY | O_DIRECTORY | O_CLOEXEC);
        if (directory_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("getdents64:SHORT_DIRENT_BUFFER", syscall(SYS_getdents64, directory_fd, scratch, 1), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-getdents64.raw-differential SHORT_DIRENT_BUFFER pass");
        if (restore_fds()) return 1;
        if (close(directory_fd)) return 1;
    }
    {
        int directory_fd = open(".", O_RDONLY | O_DIRECTORY | O_CLOEXEC);
        if (directory_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("getdents64:UNWRITABLE_DIRENT", syscall(SYS_getdents64, directory_fd, (void *)1, sizeof(scratch)), EFAULT, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-getdents64.raw-differential UNWRITABLE_DIRENT pass");
        if (restore_fds()) return 1;
        if (close(directory_fd)) return 1;
    }
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("getdents64:MISSING_FD_AND_SHORT_DIRENT_BUFFER", syscall(SYS_getdents64, -1, scratch, 1), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-getdents64.raw-differential MISSING_FD_AND_SHORT_DIRENT_BUFFER pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("getdents64:MISSING_FD_AND_UNWRITABLE_DIRENT", syscall(SYS_getdents64, -1, (void *)1, sizeof(scratch)), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-getdents64.raw-differential MISSING_FD_AND_UNWRITABLE_DIRENT pass");
    if (restore_fds()) return 1;
    {
        int control_fd = open("/dev/null", O_RDONLY | O_CLOEXEC);
        if (control_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("getdents64:NOT_DIR_FD_AND_SHORT_DIRENT_BUFFER", syscall(SYS_getdents64, control_fd, scratch, 1), ENOTDIR, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-getdents64.raw-differential NOT_DIR_FD_AND_SHORT_DIRENT_BUFFER pass");
        if (restore_fds()) return 1;
        if (close(control_fd)) return 1;
    }
    {
        int control_fd = open("/dev/null", O_RDONLY | O_CLOEXEC);
        if (control_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("getdents64:NOT_DIR_FD_AND_UNWRITABLE_DIRENT", syscall(SYS_getdents64, control_fd, (void *)1, sizeof(scratch)), ENOTDIR, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-getdents64.raw-differential NOT_DIR_FD_AND_UNWRITABLE_DIRENT pass");
        if (restore_fds()) return 1;
        if (close(control_fd)) return 1;
    }
    {
        int directory_fd = open(".", O_RDONLY | O_DIRECTORY | O_CLOEXEC);
        if (directory_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("getdents64:SHORT_DIRENT_BUFFER_AND_UNWRITABLE_DIRENT", syscall(SYS_getdents64, directory_fd, (void *)1, 1), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-getdents64.raw-differential SHORT_DIRENT_BUFFER_AND_UNWRITABLE_DIRENT pass");
        if (restore_fds()) return 1;
        if (close(directory_fd)) return 1;
    }
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-getdents64.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-getdents64.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-readlink.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("readlink:EMPTY_READLINK_BUFFER", syscall(SYS_readlink, "/proc/self", scratch, 0), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-readlink.raw-differential EMPTY_READLINK_BUFFER pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("readlink:UNREADABLE_NAME", syscall(SYS_readlink, (const char *)1, scratch, 1), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-readlink.raw-differential UNREADABLE_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("readlink:REGULAR_PATH", syscall(SYS_readlink, "/proc/self/status", scratch, 1), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-readlink.raw-differential REGULAR_PATH pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("readlink:EMPTY_READLINK_BUFFER_AND_UNREADABLE_NAME", syscall(SYS_readlink, (const char *)1, scratch, 0), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-readlink.raw-differential EMPTY_READLINK_BUFFER_AND_UNREADABLE_NAME pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-readlink.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-readlink.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-readlinkat.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("readlinkat:EMPTY_READLINK_BUFFER", syscall(SYS_readlinkat, AT_FDCWD, "/proc/self", scratch, 0), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-readlinkat.raw-differential EMPTY_READLINK_BUFFER pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("readlinkat:UNREADABLE_NAME", syscall(SYS_readlinkat, AT_FDCWD, (const char *)1, scratch, 1), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-readlinkat.raw-differential UNREADABLE_NAME pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("readlinkat:REGULAR_PATH", syscall(SYS_readlinkat, AT_FDCWD, "/proc/self/status", scratch, 1), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-readlinkat.raw-differential REGULAR_PATH pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("readlinkat:EMPTY_READLINK_BUFFER_AND_UNREADABLE_NAME", syscall(SYS_readlinkat, AT_FDCWD, (const char *)1, scratch, 0), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-readlinkat.raw-differential EMPTY_READLINK_BUFFER_AND_UNREADABLE_NAME pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-readlinkat.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-readlinkat.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-syncfs.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("syncfs:MISSING_FD", syscall(SYS_syncfs, -1), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-syncfs.raw-differential MISSING_FD pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-syncfs.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-syncfs.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-getcwd.raw-differential");
    {
        int saved_cwd = open(".", O_RDONLY | O_DIRECTORY | O_CLOEXEC);
        char cwd_directory[] = "/tmp/errno-getcwd.XXXXXX";
        char cwd_path[PATH_MAX];
        int made_cwd = 0;
        if ((saved_cwd < 0 || !(made_cwd = mkdtemp(cwd_directory) != NULL) || !realpath(cwd_directory, cwd_path) || chdir(cwd_path)) && (made_cwd ? rmdir(cwd_directory) : 0, saved_cwd >= 0 ? close(saved_cwd) : 0, 1)) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("getcwd:SHORT_CWD_BUFFER", syscall(SYS_getcwd, scratch, 1UL), ERANGE, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-getcwd.raw-differential SHORT_CWD_BUFFER pass");
        if (restore_fds()) return 1;
        if (fchdir(saved_cwd) || close(saved_cwd) || rmdir(cwd_directory)) return 1;
    }
    {
        int saved_cwd = open(".", O_RDONLY | O_DIRECTORY | O_CLOEXEC);
        char cwd_directory[] = "/tmp/errno-getcwd.XXXXXX";
        char cwd_path[PATH_MAX];
        int made_cwd = 0;
        if ((saved_cwd < 0 || !(made_cwd = mkdtemp(cwd_directory) != NULL) || !realpath(cwd_directory, cwd_path) || chdir(cwd_path)) && (made_cwd ? rmdir(cwd_directory) : 0, saved_cwd >= 0 ? close(saved_cwd) : 0, 1)) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("getcwd:UNWRITABLE_CWD", syscall(SYS_getcwd, (void *)1, sizeof(scratch)), EFAULT, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-getcwd.raw-differential UNWRITABLE_CWD pass");
        if (restore_fds()) return 1;
        if (fchdir(saved_cwd) || close(saved_cwd) || rmdir(cwd_directory)) return 1;
    }
    {
        int saved_cwd = open(".", O_RDONLY | O_DIRECTORY | O_CLOEXEC);
        char cwd_directory[] = "/tmp/errno-getcwd.XXXXXX";
        char cwd_path[PATH_MAX];
        int made_cwd = 0;
        if ((saved_cwd < 0 || !(made_cwd = mkdtemp(cwd_directory) != NULL) || !realpath(cwd_directory, cwd_path) || chdir(cwd_path)) && (made_cwd ? rmdir(cwd_directory) : 0, saved_cwd >= 0 ? close(saved_cwd) : 0, 1)) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("getcwd:SHORT_CWD_BUFFER_AND_UNWRITABLE_CWD", syscall(SYS_getcwd, (void *)1, 1UL), ERANGE, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-getcwd.raw-differential SHORT_CWD_BUFFER_AND_UNWRITABLE_CWD pass");
        if (restore_fds()) return 1;
        if (fchdir(saved_cwd) || close(saved_cwd) || rmdir(cwd_directory)) return 1;
    }
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-getcwd.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-getcwd.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-readv.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("readv:MISSING_FD", syscall(SYS_readv, -1, empty_iovs, 1UL), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-readv.raw-differential MISSING_FD pass");
    if (restore_fds()) return 1;
    {
        int discard_fd = open("/dev/null", O_RDWR | O_CLOEXEC);
        if (discard_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("readv:TOO_MANY_IOVECS", syscall(SYS_readv, discard_fd, empty_iovs, 1025UL), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-readv.raw-differential TOO_MANY_IOVECS pass");
        if (restore_fds()) return 1;
        if (close(discard_fd)) return 1;
    }
    {
        int discard_fd = open("/dev/null", O_RDWR | O_CLOEXEC);
        if (discard_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("readv:UNREADABLE_IOVECS", syscall(SYS_readv, discard_fd, (void *)1, 1UL), EFAULT, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-readv.raw-differential UNREADABLE_IOVECS pass");
        if (restore_fds()) return 1;
        if (close(discard_fd)) return 1;
    }
    {
        int discard_fd = open("/dev/null", O_RDWR | O_CLOEXEC);
        if (discard_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("readv:SIGNED_NEGATIVE_IOV_LEN", syscall(SYS_readv, discard_fd, negative_iov, 1UL), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-readv.raw-differential SIGNED_NEGATIVE_IOV_LEN pass");
        if (restore_fds()) return 1;
        if (close(discard_fd)) return 1;
    }
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("readv:MISSING_FD_AND_TOO_MANY_IOVECS", syscall(SYS_readv, -1, empty_iovs, 1025UL), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-readv.raw-differential MISSING_FD_AND_TOO_MANY_IOVECS pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("readv:MISSING_FD_AND_UNREADABLE_IOVECS", syscall(SYS_readv, -1, (void *)1, 1UL), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-readv.raw-differential MISSING_FD_AND_UNREADABLE_IOVECS pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("readv:MISSING_FD_AND_SIGNED_NEGATIVE_IOV_LEN", syscall(SYS_readv, -1, negative_iov, 1UL), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-readv.raw-differential MISSING_FD_AND_SIGNED_NEGATIVE_IOV_LEN pass");
    if (restore_fds()) return 1;
    {
        int discard_fd = open("/dev/null", O_RDWR | O_CLOEXEC);
        if (discard_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("readv:TOO_MANY_IOVECS_AND_UNREADABLE_IOVECS", syscall(SYS_readv, discard_fd, (void *)1, 1025UL), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-readv.raw-differential TOO_MANY_IOVECS_AND_UNREADABLE_IOVECS pass");
        if (restore_fds()) return 1;
        if (close(discard_fd)) return 1;
    }
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-readv.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-readv.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-writev.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("writev:MISSING_FD", syscall(SYS_writev, -1, empty_iovs, 1UL), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-writev.raw-differential MISSING_FD pass");
    if (restore_fds()) return 1;
    {
        int discard_fd = open("/dev/null", O_RDWR | O_CLOEXEC);
        if (discard_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("writev:TOO_MANY_IOVECS", syscall(SYS_writev, discard_fd, empty_iovs, 1025UL), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-writev.raw-differential TOO_MANY_IOVECS pass");
        if (restore_fds()) return 1;
        if (close(discard_fd)) return 1;
    }
    {
        int discard_fd = open("/dev/null", O_RDWR | O_CLOEXEC);
        if (discard_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("writev:UNREADABLE_IOVECS", syscall(SYS_writev, discard_fd, (void *)1, 1UL), EFAULT, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-writev.raw-differential UNREADABLE_IOVECS pass");
        if (restore_fds()) return 1;
        if (close(discard_fd)) return 1;
    }
    {
        int discard_fd = open("/dev/null", O_RDWR | O_CLOEXEC);
        if (discard_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("writev:SIGNED_NEGATIVE_IOV_LEN", syscall(SYS_writev, discard_fd, negative_iov, 1UL), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-writev.raw-differential SIGNED_NEGATIVE_IOV_LEN pass");
        if (restore_fds()) return 1;
        if (close(discard_fd)) return 1;
    }
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("writev:MISSING_FD_AND_TOO_MANY_IOVECS", syscall(SYS_writev, -1, empty_iovs, 1025UL), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-writev.raw-differential MISSING_FD_AND_TOO_MANY_IOVECS pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("writev:MISSING_FD_AND_UNREADABLE_IOVECS", syscall(SYS_writev, -1, (void *)1, 1UL), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-writev.raw-differential MISSING_FD_AND_UNREADABLE_IOVECS pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("writev:MISSING_FD_AND_SIGNED_NEGATIVE_IOV_LEN", syscall(SYS_writev, -1, negative_iov, 1UL), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-writev.raw-differential MISSING_FD_AND_SIGNED_NEGATIVE_IOV_LEN pass");
    if (restore_fds()) return 1;
    {
        int discard_fd = open("/dev/null", O_RDWR | O_CLOEXEC);
        if (discard_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("writev:TOO_MANY_IOVECS_AND_UNREADABLE_IOVECS", syscall(SYS_writev, discard_fd, (void *)1, 1025UL), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-writev.raw-differential TOO_MANY_IOVECS_AND_UNREADABLE_IOVECS pass");
        if (restore_fds()) return 1;
        if (close(discard_fd)) return 1;
    }
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-writev.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-writev.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-lseek.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("lseek:MISSING_FD", syscall(SYS_lseek, -1, 0L, SEEK_SET), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-lseek.raw-differential MISSING_FD pass");
    if (restore_fds()) return 1;
    {
        int control_fd = open("/dev/null", O_RDONLY | O_CLOEXEC);
        if (control_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("lseek:INVALID_WHENCE", syscall(SYS_lseek, control_fd, 0L, 5), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-lseek.raw-differential INVALID_WHENCE pass");
        if (restore_fds()) return 1;
        if (close(control_fd)) return 1;
    }
    {
        int seek_pipe[2];
        if (pipe(seek_pipe)) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("lseek:NONSEEKABLE_FD", syscall(SYS_lseek, seek_pipe[0], 0L, SEEK_SET), ESPIPE, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-lseek.raw-differential NONSEEKABLE_FD pass");
        if (restore_fds()) return 1;
        if (close_pair(seek_pipe)) return 1;
    }
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("lseek:MISSING_FD_AND_INVALID_WHENCE", syscall(SYS_lseek, -1, 0L, 5), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-lseek.raw-differential MISSING_FD_AND_INVALID_WHENCE pass");
    if (restore_fds()) return 1;
    {
        int seek_pipe[2];
        if (pipe(seek_pipe)) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("lseek:INVALID_WHENCE_AND_NONSEEKABLE_FD", syscall(SYS_lseek, seek_pipe[0], 0L, 5), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-lseek.raw-differential INVALID_WHENCE_AND_NONSEEKABLE_FD pass");
        if (restore_fds()) return 1;
        if (close_pair(seek_pipe)) return 1;
    }
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-lseek.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-lseek.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-pread64.raw-differential");
    {
        FILE *regular_file = tmpfile();
        int regular_fd = regular_file ? fileno(regular_file) : -1;
        if (regular_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("pread64:NEGATIVE_OFFSET", syscall(SYS_pread64, regular_fd, scratch, 0UL, -1L), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-pread64.raw-differential NEGATIVE_OFFSET pass");
        if (restore_fds()) return 1;
        if (fclose(regular_file)) return 1;
    }
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("pread64:MISSING_FD", syscall(SYS_pread64, -1, scratch, 0UL, 0L), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-pread64.raw-differential MISSING_FD pass");
    if (restore_fds()) return 1;
    {
        int seek_pipe[2];
        if (pipe(seek_pipe)) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("pread64:NONSEEKABLE_FD", syscall(SYS_pread64, seek_pipe[0], scratch, 0UL, 0L), ESPIPE, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-pread64.raw-differential NONSEEKABLE_FD pass");
        if (restore_fds()) return 1;
        if (close_pair(seek_pipe)) return 1;
    }
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("pread64:NEGATIVE_OFFSET_AND_MISSING_FD", syscall(SYS_pread64, -1, scratch, 0UL, -1L), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-pread64.raw-differential NEGATIVE_OFFSET_AND_MISSING_FD pass");
    if (restore_fds()) return 1;
    {
        int seek_pipe[2];
        if (pipe(seek_pipe)) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("pread64:NEGATIVE_OFFSET_AND_NONSEEKABLE_FD", syscall(SYS_pread64, seek_pipe[0], scratch, 0UL, -1L), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-pread64.raw-differential NEGATIVE_OFFSET_AND_NONSEEKABLE_FD pass");
        if (restore_fds()) return 1;
        if (close_pair(seek_pipe)) return 1;
    }
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-pread64.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-pread64.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-pwrite64.raw-differential");
    {
        FILE *regular_file = tmpfile();
        int regular_fd = regular_file ? fileno(regular_file) : -1;
        if (regular_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("pwrite64:NEGATIVE_OFFSET", syscall(SYS_pwrite64, regular_fd, scratch, 0UL, -1L), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-pwrite64.raw-differential NEGATIVE_OFFSET pass");
        if (restore_fds()) return 1;
        if (fclose(regular_file)) return 1;
    }
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("pwrite64:MISSING_FD", syscall(SYS_pwrite64, -1, scratch, 0UL, 0L), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-pwrite64.raw-differential MISSING_FD pass");
    if (restore_fds()) return 1;
    {
        int seek_pipe[2];
        if (pipe(seek_pipe)) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("pwrite64:NONSEEKABLE_FD", syscall(SYS_pwrite64, seek_pipe[1], scratch, 0UL, 0L), ESPIPE, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-pwrite64.raw-differential NONSEEKABLE_FD pass");
        if (restore_fds()) return 1;
        if (close_pair(seek_pipe)) return 1;
    }
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("pwrite64:NEGATIVE_OFFSET_AND_MISSING_FD", syscall(SYS_pwrite64, -1, scratch, 0UL, -1L), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-pwrite64.raw-differential NEGATIVE_OFFSET_AND_MISSING_FD pass");
    if (restore_fds()) return 1;
    {
        int seek_pipe[2];
        if (pipe(seek_pipe)) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("pwrite64:NEGATIVE_OFFSET_AND_NONSEEKABLE_FD", syscall(SYS_pwrite64, seek_pipe[1], scratch, 0UL, -1L), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-pwrite64.raw-differential NEGATIVE_OFFSET_AND_NONSEEKABLE_FD pass");
        if (restore_fds()) return 1;
        if (close_pair(seek_pipe)) return 1;
    }
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-pwrite64.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-pwrite64.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-fsync.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("fsync:MISSING_FD", syscall(SYS_fsync, -1), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-fsync.raw-differential MISSING_FD pass");
    if (restore_fds()) return 1;
    {
        int discard_fd = open("/dev/null", O_RDWR | O_CLOEXEC);
        if (discard_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("fsync:NON_FSYNC_FD", syscall(SYS_fsync, discard_fd), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-fsync.raw-differential NON_FSYNC_FD pass");
        if (restore_fds()) return 1;
        if (close(discard_fd)) return 1;
    }
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-fsync.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-fsync.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-fdatasync.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("fdatasync:MISSING_FD", syscall(SYS_fdatasync, -1), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-fdatasync.raw-differential MISSING_FD pass");
    if (restore_fds()) return 1;
    {
        int discard_fd = open("/dev/null", O_RDWR | O_CLOEXEC);
        if (discard_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("fdatasync:NON_FSYNC_FD", syscall(SYS_fdatasync, discard_fd), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-fdatasync.raw-differential NON_FSYNC_FD pass");
        if (restore_fds()) return 1;
        if (close(discard_fd)) return 1;
    }
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-fdatasync.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-fdatasync.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-truncate.raw-differential");
    {
        FILE *regular_file = tmpfile();
        int regular_fd = regular_file ? fileno(regular_file) : -1;
        char temporary_path[64];
        if (regular_fd < 0 || snprintf(temporary_path, sizeof(temporary_path), "/proc/self/fd/%d", regular_fd) < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("truncate:NEGATIVE_LENGTH", syscall(SYS_truncate, temporary_path, -1L), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-truncate.raw-differential NEGATIVE_LENGTH pass");
        if (restore_fds()) return 1;
        if (fclose(regular_file)) return 1;
    }
    {
        char private_dir[] = "/tmp/errno-priority-dir.XXXXXX";
        if (!mkdtemp(private_dir)) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("truncate:DIRECTORY_PATH", syscall(SYS_truncate, private_dir, 0L), EISDIR, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-truncate.raw-differential DIRECTORY_PATH pass");
        if (restore_fds()) return 1;
        if (rmdir(private_dir)) return 1;
    }
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("truncate:NONREGULAR_PATH", syscall(SYS_truncate, "/dev/null", 0L), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-truncate.raw-differential NONREGULAR_PATH pass");
    if (restore_fds()) return 1;
    {
        char private_dir[] = "/tmp/errno-priority-dir.XXXXXX";
        if (!mkdtemp(private_dir)) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("truncate:NEGATIVE_LENGTH_AND_DIRECTORY_PATH", syscall(SYS_truncate, private_dir, -1L), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-truncate.raw-differential NEGATIVE_LENGTH_AND_DIRECTORY_PATH pass");
        if (restore_fds()) return 1;
        if (rmdir(private_dir)) return 1;
    }
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-truncate.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-truncate.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-ftruncate.raw-differential");
    {
        FILE *regular_file = tmpfile();
        int regular_fd = regular_file ? fileno(regular_file) : -1;
        if (regular_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("ftruncate:NEGATIVE_LENGTH", syscall(SYS_ftruncate, regular_fd, -1L), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-ftruncate.raw-differential NEGATIVE_LENGTH pass");
        if (restore_fds()) return 1;
        if (fclose(regular_file)) return 1;
    }
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("ftruncate:MISSING_FD", syscall(SYS_ftruncate, -1, 0L), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-ftruncate.raw-differential MISSING_FD pass");
    if (restore_fds()) return 1;
    {
        int control_fd = open("/dev/null", O_RDONLY | O_CLOEXEC);
        if (control_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("ftruncate:NOT_REGULAR_FD", syscall(SYS_ftruncate, control_fd, 0L), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-ftruncate.raw-differential NOT_REGULAR_FD pass");
        if (restore_fds()) return 1;
        if (close(control_fd)) return 1;
    }
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("ftruncate:NEGATIVE_LENGTH_AND_MISSING_FD", syscall(SYS_ftruncate, -1, -1L), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-ftruncate.raw-differential NEGATIVE_LENGTH_AND_MISSING_FD pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-ftruncate.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-ftruncate.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-pipe.raw-differential");
    {
        int result_pair[2] = {-1, -1};
        if (prepare_fds(1)) return 1;
        errno = 0;
        const long rc = syscall(SYS_pipe, result_pair);
        if (check_result("pipe:FULL_TABLE", rc, EMFILE, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-pipe.raw-differential FULL_TABLE pass");
        if (restore_fds()) return 1;
        if (rc == 0 && close_pair(result_pair)) return 1;
    }
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("pipe:UNWRITABLE_FD_PAIR", syscall(SYS_pipe, (void *)1), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-pipe.raw-differential UNWRITABLE_FD_PAIR pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("pipe:FULL_TABLE_AND_UNWRITABLE_FD_PAIR", syscall(SYS_pipe, (void *)1), EMFILE, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-pipe.raw-differential FULL_TABLE_AND_UNWRITABLE_FD_PAIR pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-pipe.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-pipe.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-pipe2.raw-differential");
    {
        int result_pair[2] = {-1, -1};
        if (prepare_fds(0)) return 1;
        errno = 0;
        const long rc = syscall(SYS_pipe2, result_pair, 0x1);
        if (check_result("pipe2:INVALID_FD_FLAGS", rc, EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-pipe2.raw-differential INVALID_FD_FLAGS pass");
        if (restore_fds()) return 1;
        if (rc == 0 && close_pair(result_pair)) return 1;
    }
    {
        int result_pair[2] = {-1, -1};
        if (prepare_fds(1)) return 1;
        errno = 0;
        const long rc = syscall(SYS_pipe2, result_pair, 0);
        if (check_result("pipe2:FULL_TABLE", rc, EMFILE, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-pipe2.raw-differential FULL_TABLE pass");
        if (restore_fds()) return 1;
        if (rc == 0 && close_pair(result_pair)) return 1;
    }
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("pipe2:UNWRITABLE_FD_PAIR", syscall(SYS_pipe2, (void *)1, 0), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-pipe2.raw-differential UNWRITABLE_FD_PAIR pass");
    if (restore_fds()) return 1;
    {
        int result_pair[2] = {-1, -1};
        if (prepare_fds(1)) return 1;
        errno = 0;
        const long rc = syscall(SYS_pipe2, result_pair, 0x1);
        if (check_result("pipe2:INVALID_FD_FLAGS_AND_FULL_TABLE", rc, EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-pipe2.raw-differential INVALID_FD_FLAGS_AND_FULL_TABLE pass");
        if (restore_fds()) return 1;
        if (rc == 0 && close_pair(result_pair)) return 1;
    }
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("pipe2:INVALID_FD_FLAGS_AND_UNWRITABLE_FD_PAIR", syscall(SYS_pipe2, (void *)1, 0x1), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-pipe2.raw-differential INVALID_FD_FLAGS_AND_UNWRITABLE_FD_PAIR pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("pipe2:FULL_TABLE_AND_UNWRITABLE_FD_PAIR", syscall(SYS_pipe2, (void *)1, 0), EMFILE, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-pipe2.raw-differential FULL_TABLE_AND_UNWRITABLE_FD_PAIR pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-pipe2.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-pipe2.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-pidfd_open.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("pidfd_open:INVALID_FD_FLAGS", syscall(SYS_pidfd_open, getpid(), 0x1), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-pidfd_open.raw-differential INVALID_FD_FLAGS pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("pidfd_open:NONPOSITIVE_PID", syscall(SYS_pidfd_open, 0, 0), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-pidfd_open.raw-differential NONPOSITIVE_PID pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("pidfd_open:MISSING_PID", syscall(SYS_pidfd_open, 0x7fffffff, 0), ESRCH, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-pidfd_open.raw-differential MISSING_PID pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("pidfd_open:FULL_TABLE", syscall(SYS_pidfd_open, getpid(), 0), EMFILE, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-pidfd_open.raw-differential FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("pidfd_open:INVALID_FD_FLAGS_AND_MISSING_PID", syscall(SYS_pidfd_open, 0x7fffffff, 0x1), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-pidfd_open.raw-differential INVALID_FD_FLAGS_AND_MISSING_PID pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("pidfd_open:INVALID_FD_FLAGS_AND_FULL_TABLE", syscall(SYS_pidfd_open, getpid(), 0x1), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-pidfd_open.raw-differential INVALID_FD_FLAGS_AND_FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("pidfd_open:NONPOSITIVE_PID_AND_FULL_TABLE", syscall(SYS_pidfd_open, 0, 0), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-pidfd_open.raw-differential NONPOSITIVE_PID_AND_FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("pidfd_open:MISSING_PID_AND_FULL_TABLE", syscall(SYS_pidfd_open, 0x7fffffff, 0), ESRCH, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-pidfd_open.raw-differential MISSING_PID_AND_FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-pidfd_open.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-pidfd_open.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-cachestat.raw-differential");
    {
        const unsigned long cache_range[2] = {0, 1};
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("cachestat:MISSING_FD", syscall(451, -1, cache_range, scratch, 0), EBADF, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-cachestat.raw-differential MISSING_FD pass");
        if (restore_fds()) return 1;
    }
    {
        FILE *regular_file = tmpfile();
        int regular_fd = regular_file ? fileno(regular_file) : -1;
        if (regular_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("cachestat:UNREADABLE_CACHE_RANGE", syscall(451, regular_fd, (void *)1, scratch, 0), EFAULT, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-cachestat.raw-differential UNREADABLE_CACHE_RANGE pass");
        if (restore_fds()) return 1;
        if (fclose(regular_file)) return 1;
    }
    {
        FILE *regular_file = tmpfile();
        int regular_fd = regular_file ? fileno(regular_file) : -1;
        if (regular_fd < 0) return 1;
        const unsigned long cache_range[2] = {0, 1};
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("cachestat:NONZERO_CACHE_FLAGS", syscall(451, regular_fd, cache_range, scratch, 1U), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-cachestat.raw-differential NONZERO_CACHE_FLAGS pass");
        if (restore_fds()) return 1;
        if (fclose(regular_file)) return 1;
    }
    {
        FILE *regular_file = tmpfile();
        int regular_fd = regular_file ? fileno(regular_file) : -1;
        if (regular_fd < 0) return 1;
        const unsigned long cache_range[2] = {0, 1};
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("cachestat:UNWRITABLE_CACHESTAT", syscall(451, regular_fd, cache_range, (void *)1, 0), EFAULT, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-cachestat.raw-differential UNWRITABLE_CACHESTAT pass");
        if (restore_fds()) return 1;
        if (fclose(regular_file)) return 1;
    }
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("cachestat:MISSING_FD_AND_UNREADABLE_CACHE_RANGE", syscall(451, -1, (void *)1, scratch, 0), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-cachestat.raw-differential MISSING_FD_AND_UNREADABLE_CACHE_RANGE pass");
    if (restore_fds()) return 1;
    {
        const unsigned long cache_range[2] = {0, 1};
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("cachestat:MISSING_FD_AND_NONZERO_CACHE_FLAGS", syscall(451, -1, cache_range, scratch, 1U), EBADF, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-cachestat.raw-differential MISSING_FD_AND_NONZERO_CACHE_FLAGS pass");
        if (restore_fds()) return 1;
    }
    {
        const unsigned long cache_range[2] = {0, 1};
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("cachestat:MISSING_FD_AND_UNWRITABLE_CACHESTAT", syscall(451, -1, cache_range, (void *)1, 0), EBADF, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-cachestat.raw-differential MISSING_FD_AND_UNWRITABLE_CACHESTAT pass");
        if (restore_fds()) return 1;
    }
    {
        FILE *regular_file = tmpfile();
        int regular_fd = regular_file ? fileno(regular_file) : -1;
        if (regular_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("cachestat:UNREADABLE_CACHE_RANGE_AND_NONZERO_CACHE_FLAGS", syscall(451, regular_fd, (void *)1, scratch, 1U), EFAULT, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-cachestat.raw-differential UNREADABLE_CACHE_RANGE_AND_NONZERO_CACHE_FLAGS pass");
        if (restore_fds()) return 1;
        if (fclose(regular_file)) return 1;
    }
    {
        FILE *regular_file = tmpfile();
        int regular_fd = regular_file ? fileno(regular_file) : -1;
        if (regular_fd < 0) return 1;
        const unsigned long cache_range[2] = {0, 1};
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("cachestat:NONZERO_CACHE_FLAGS_AND_UNWRITABLE_CACHESTAT", syscall(451, regular_fd, cache_range, (void *)1, 1U), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-cachestat.raw-differential NONZERO_CACHE_FLAGS_AND_UNWRITABLE_CACHESTAT pass");
        if (restore_fds()) return 1;
        if (fclose(regular_file)) return 1;
    }
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-cachestat.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-cachestat.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-inotify_init1.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("inotify_init1:INVALID_FD_FLAGS", syscall(SYS_inotify_init1, 0x1), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-inotify_init1.raw-differential INVALID_FD_FLAGS pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("inotify_init1:FULL_TABLE", syscall(SYS_inotify_init1, 0), EMFILE, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-inotify_init1.raw-differential FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("inotify_init1:INVALID_FD_FLAGS_AND_FULL_TABLE", syscall(SYS_inotify_init1, 0x1), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-inotify_init1.raw-differential INVALID_FD_FLAGS_AND_FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-inotify_init1.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-inotify_init1.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-signalfd.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("signalfd:WRONG_SIGNAL_SIZE", syscall(SYS_signalfd, -1, scratch, 9), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-signalfd.raw-differential WRONG_SIGNAL_SIZE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("signalfd:UNREADABLE_MASK", syscall(SYS_signalfd, -1, (void *)1, 8), EFAULT, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-signalfd.raw-differential UNREADABLE_MASK pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("signalfd:FULL_TABLE", syscall(SYS_signalfd, -1, scratch, 8), EMFILE, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-signalfd.raw-differential FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("signalfd:WRONG_SIGNAL_SIZE_AND_UNREADABLE_MASK", syscall(SYS_signalfd, -1, (void *)1, 9), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-signalfd.raw-differential WRONG_SIGNAL_SIZE_AND_UNREADABLE_MASK pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("signalfd:WRONG_SIGNAL_SIZE_AND_FULL_TABLE", syscall(SYS_signalfd, -1, scratch, 9), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-signalfd.raw-differential WRONG_SIGNAL_SIZE_AND_FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("signalfd:UNREADABLE_MASK_AND_FULL_TABLE", syscall(SYS_signalfd, -1, (void *)1, 8), EFAULT, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-signalfd.raw-differential UNREADABLE_MASK_AND_FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-signalfd.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-signalfd.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-signalfd4.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("signalfd4:WRONG_SIGNAL_SIZE", syscall(SYS_signalfd4, -1, scratch, 9, 0), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-signalfd4.raw-differential WRONG_SIGNAL_SIZE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("signalfd4:UNREADABLE_MASK", syscall(SYS_signalfd4, -1, (void *)1, 8, 0), EFAULT, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-signalfd4.raw-differential UNREADABLE_MASK pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("signalfd4:INVALID_FD_FLAGS", syscall(SYS_signalfd4, -1, scratch, 8, 0x1), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-signalfd4.raw-differential INVALID_FD_FLAGS pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("signalfd4:FULL_TABLE", syscall(SYS_signalfd4, -1, scratch, 8, 0), EMFILE, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-signalfd4.raw-differential FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("signalfd4:WRONG_SIGNAL_SIZE_AND_UNREADABLE_MASK", syscall(SYS_signalfd4, -1, (void *)1, 9, 0), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-signalfd4.raw-differential WRONG_SIGNAL_SIZE_AND_UNREADABLE_MASK pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("signalfd4:WRONG_SIGNAL_SIZE_AND_FULL_TABLE", syscall(SYS_signalfd4, -1, scratch, 9, 0), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-signalfd4.raw-differential WRONG_SIGNAL_SIZE_AND_FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("signalfd4:UNREADABLE_MASK_AND_INVALID_FD_FLAGS", syscall(SYS_signalfd4, -1, (void *)1, 8, 0x1), EFAULT, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-signalfd4.raw-differential UNREADABLE_MASK_AND_INVALID_FD_FLAGS pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("signalfd4:UNREADABLE_MASK_AND_FULL_TABLE", syscall(SYS_signalfd4, -1, (void *)1, 8, 0), EFAULT, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-signalfd4.raw-differential UNREADABLE_MASK_AND_FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("signalfd4:INVALID_FD_FLAGS_AND_FULL_TABLE", syscall(SYS_signalfd4, -1, scratch, 8, 0x1), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-signalfd4.raw-differential INVALID_FD_FLAGS_AND_FULL_TABLE pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-signalfd4.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-signalfd4.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-timerfd_create.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("timerfd_create:INVALID_FD_FLAGS", syscall(SYS_timerfd_create, 1, 0x1), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-timerfd_create.raw-differential INVALID_FD_FLAGS pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("timerfd_create:INVALID_TIMER_CLOCK", syscall(SYS_timerfd_create, 0x7fffffff, 0), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-timerfd_create.raw-differential INVALID_TIMER_CLOCK pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("timerfd_create:FULL_TIMER_TABLE", syscall(SYS_timerfd_create, 1, 0), EMFILE, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-timerfd_create.raw-differential FULL_TIMER_TABLE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("timerfd_create:INVALID_FD_FLAGS_AND_FULL_TIMER_TABLE", syscall(SYS_timerfd_create, 1, 0x1), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-timerfd_create.raw-differential INVALID_FD_FLAGS_AND_FULL_TIMER_TABLE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(1)) return 1;
    errno = 0;
    if (check_result("timerfd_create:INVALID_TIMER_CLOCK_AND_FULL_TIMER_TABLE", syscall(SYS_timerfd_create, 0x7fffffff, 0), EINVAL, 1))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-timerfd_create.raw-differential INVALID_TIMER_CLOCK_AND_FULL_TIMER_TABLE pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-timerfd_create.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-timerfd_create.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-timerfd_settime.raw-differential");
    {
        long timer_fd = syscall(SYS_timerfd_create, 1, 0);
        if (timer_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("timerfd_settime:UNREADABLE_NEW_TIMER", syscall(SYS_timerfd_settime, timer_fd, 0, (void *)1, NULL), EFAULT, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-timerfd_settime.raw-differential UNREADABLE_NEW_TIMER pass");
        if (restore_fds()) return 1;
        if (close((int)timer_fd)) return 1;
    }
    {
        long timer_fd = syscall(SYS_timerfd_create, 1, 0);
        if (timer_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("timerfd_settime:INVALID_FD_FLAGS", syscall(SYS_timerfd_settime, timer_fd, 0x4, zero_time, NULL), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-timerfd_settime.raw-differential INVALID_FD_FLAGS pass");
        if (restore_fds()) return 1;
        if (close((int)timer_fd)) return 1;
    }
    {
        long timer_fd = syscall(SYS_timerfd_create, 1, 0);
        if (timer_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("timerfd_settime:INVALID_TIMER_INTERVAL", syscall(SYS_timerfd_settime, timer_fd, 0, negative_time, NULL), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-timerfd_settime.raw-differential INVALID_TIMER_INTERVAL pass");
        if (restore_fds()) return 1;
        if (close((int)timer_fd)) return 1;
    }
    {
        long timer_fd = syscall(SYS_timerfd_create, 1, 0);
        if (timer_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("timerfd_settime:INVALID_TIMER_EXPIRATION", syscall(SYS_timerfd_settime, timer_fd, 0, negative_expiration, NULL), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-timerfd_settime.raw-differential INVALID_TIMER_EXPIRATION pass");
        if (restore_fds()) return 1;
        if (close((int)timer_fd)) return 1;
    }
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("timerfd_settime:MISSING_TIMER_FD", syscall(SYS_timerfd_settime, -1, 0, zero_time, NULL), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-timerfd_settime.raw-differential MISSING_TIMER_FD pass");
    if (restore_fds()) return 1;
    {
        int control_fd = open("/dev/null", O_RDONLY | O_CLOEXEC);
        if (control_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("timerfd_settime:NON_TIMER_FD", syscall(SYS_timerfd_settime, control_fd, 0, zero_time, NULL), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-timerfd_settime.raw-differential NON_TIMER_FD pass");
        if (restore_fds()) return 1;
        if (close(control_fd)) return 1;
    }
    {
        long timer_fd = syscall(SYS_timerfd_create, 1, 0);
        if (timer_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("timerfd_settime:UNWRITABLE_TIMER", syscall(SYS_timerfd_settime, timer_fd, 0, zero_time, (void *)1), EFAULT, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-timerfd_settime.raw-differential UNWRITABLE_TIMER pass");
        if (restore_fds()) return 1;
        if (close((int)timer_fd)) return 1;
    }
    {
        long timer_fd = syscall(SYS_timerfd_create, 1, 0);
        if (timer_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("timerfd_settime:UNREADABLE_NEW_TIMER_AND_INVALID_FD_FLAGS", syscall(SYS_timerfd_settime, timer_fd, 0x4, (void *)1, NULL), EFAULT, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-timerfd_settime.raw-differential UNREADABLE_NEW_TIMER_AND_INVALID_FD_FLAGS pass");
        if (restore_fds()) return 1;
        if (close((int)timer_fd)) return 1;
    }
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("timerfd_settime:UNREADABLE_NEW_TIMER_AND_MISSING_TIMER_FD", syscall(SYS_timerfd_settime, -1, 0, (void *)1, NULL), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-timerfd_settime.raw-differential UNREADABLE_NEW_TIMER_AND_MISSING_TIMER_FD pass");
    if (restore_fds()) return 1;
    {
        int control_fd = open("/dev/null", O_RDONLY | O_CLOEXEC);
        if (control_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("timerfd_settime:UNREADABLE_NEW_TIMER_AND_NON_TIMER_FD", syscall(SYS_timerfd_settime, control_fd, 0, (void *)1, NULL), EFAULT, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-timerfd_settime.raw-differential UNREADABLE_NEW_TIMER_AND_NON_TIMER_FD pass");
        if (restore_fds()) return 1;
        if (close(control_fd)) return 1;
    }
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("timerfd_settime:INVALID_FD_FLAGS_AND_MISSING_TIMER_FD", syscall(SYS_timerfd_settime, -1, 0x4, zero_time, NULL), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-timerfd_settime.raw-differential INVALID_FD_FLAGS_AND_MISSING_TIMER_FD pass");
    if (restore_fds()) return 1;
    {
        long timer_fd = syscall(SYS_timerfd_create, 1, 0);
        if (timer_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("timerfd_settime:INVALID_FD_FLAGS_AND_UNWRITABLE_TIMER", syscall(SYS_timerfd_settime, timer_fd, 0x4, zero_time, (void *)1), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-timerfd_settime.raw-differential INVALID_FD_FLAGS_AND_UNWRITABLE_TIMER pass");
        if (restore_fds()) return 1;
        if (close((int)timer_fd)) return 1;
    }
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("timerfd_settime:INVALID_TIMER_INTERVAL_AND_MISSING_TIMER_FD", syscall(SYS_timerfd_settime, -1, 0, negative_time, NULL), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-timerfd_settime.raw-differential INVALID_TIMER_INTERVAL_AND_MISSING_TIMER_FD pass");
    if (restore_fds()) return 1;
    {
        long timer_fd = syscall(SYS_timerfd_create, 1, 0);
        if (timer_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("timerfd_settime:INVALID_TIMER_INTERVAL_AND_UNWRITABLE_TIMER", syscall(SYS_timerfd_settime, timer_fd, 0, negative_time, (void *)1), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-timerfd_settime.raw-differential INVALID_TIMER_INTERVAL_AND_UNWRITABLE_TIMER pass");
        if (restore_fds()) return 1;
        if (close((int)timer_fd)) return 1;
    }
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("timerfd_settime:INVALID_TIMER_EXPIRATION_AND_MISSING_TIMER_FD", syscall(SYS_timerfd_settime, -1, 0, negative_expiration, NULL), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-timerfd_settime.raw-differential INVALID_TIMER_EXPIRATION_AND_MISSING_TIMER_FD pass");
    if (restore_fds()) return 1;
    {
        long timer_fd = syscall(SYS_timerfd_create, 1, 0);
        if (timer_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("timerfd_settime:INVALID_TIMER_EXPIRATION_AND_UNWRITABLE_TIMER", syscall(SYS_timerfd_settime, timer_fd, 0, negative_expiration, (void *)1), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-timerfd_settime.raw-differential INVALID_TIMER_EXPIRATION_AND_UNWRITABLE_TIMER pass");
        if (restore_fds()) return 1;
        if (close((int)timer_fd)) return 1;
    }
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("timerfd_settime:MISSING_TIMER_FD_AND_UNWRITABLE_TIMER", syscall(SYS_timerfd_settime, -1, 0, zero_time, (void *)1), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-timerfd_settime.raw-differential MISSING_TIMER_FD_AND_UNWRITABLE_TIMER pass");
    if (restore_fds()) return 1;
    {
        int control_fd = open("/dev/null", O_RDONLY | O_CLOEXEC);
        if (control_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("timerfd_settime:NON_TIMER_FD_AND_UNWRITABLE_TIMER", syscall(SYS_timerfd_settime, control_fd, 0, zero_time, (void *)1), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-timerfd_settime.raw-differential NON_TIMER_FD_AND_UNWRITABLE_TIMER pass");
        if (restore_fds()) return 1;
        if (close(control_fd)) return 1;
    }
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-timerfd_settime.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-timerfd_settime.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-timerfd_gettime.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("timerfd_gettime:MISSING_TIMER_FD", syscall(SYS_timerfd_gettime, -1, scratch), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-timerfd_gettime.raw-differential MISSING_TIMER_FD pass");
    if (restore_fds()) return 1;
    {
        int control_fd = open("/dev/null", O_RDONLY | O_CLOEXEC);
        if (control_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("timerfd_gettime:NON_TIMER_FD", syscall(SYS_timerfd_gettime, control_fd, scratch), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-timerfd_gettime.raw-differential NON_TIMER_FD pass");
        if (restore_fds()) return 1;
        if (close(control_fd)) return 1;
    }
    {
        long timer_fd = syscall(SYS_timerfd_create, 1, 0);
        if (timer_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("timerfd_gettime:UNWRITABLE_TIMER", syscall(SYS_timerfd_gettime, timer_fd, (void *)1), EFAULT, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-timerfd_gettime.raw-differential UNWRITABLE_TIMER pass");
        if (restore_fds()) return 1;
        if (close((int)timer_fd)) return 1;
    }
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("timerfd_gettime:MISSING_TIMER_FD_AND_UNWRITABLE_TIMER", syscall(SYS_timerfd_gettime, -1, (void *)1), EBADF, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-timerfd_gettime.raw-differential MISSING_TIMER_FD_AND_UNWRITABLE_TIMER pass");
    if (restore_fds()) return 1;
    {
        int control_fd = open("/dev/null", O_RDONLY | O_CLOEXEC);
        if (control_fd < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("timerfd_gettime:NON_TIMER_FD_AND_UNWRITABLE_TIMER", syscall(SYS_timerfd_gettime, control_fd, (void *)1), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-timerfd_gettime.raw-differential NON_TIMER_FD_AND_UNWRITABLE_TIMER pass");
        if (restore_fds()) return 1;
        if (close(control_fd)) return 1;
    }
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-timerfd_gettime.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-timerfd_gettime.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-nanosleep.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("nanosleep:UNREADABLE_SLEEP", syscall(SYS_nanosleep, (void *)1, NULL), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-nanosleep.raw-differential UNREADABLE_SLEEP pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("nanosleep:INVALID_SLEEP", syscall(SYS_nanosleep, invalid_nsec, NULL), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-nanosleep.raw-differential INVALID_SLEEP pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-nanosleep.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-nanosleep.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-sched_getaffinity.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("sched_getaffinity:MISALIGNED_AFFINITY_SIZE", syscall(SYS_sched_getaffinity, 0, 1, scratch), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-sched_getaffinity.raw-differential MISALIGNED_AFFINITY_SIZE pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("sched_getaffinity:MISSING_PID", syscall(SYS_sched_getaffinity, 0x7fffffff, sizeof(scratch), scratch), ESRCH, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-sched_getaffinity.raw-differential MISSING_PID pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("sched_getaffinity:UNWRITABLE_AFFINITY", syscall(SYS_sched_getaffinity, 0, sizeof(scratch), (void *)1), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-sched_getaffinity.raw-differential UNWRITABLE_AFFINITY pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("sched_getaffinity:MISALIGNED_AFFINITY_SIZE_AND_MISSING_PID", syscall(SYS_sched_getaffinity, 0x7fffffff, 1, scratch), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-sched_getaffinity.raw-differential MISALIGNED_AFFINITY_SIZE_AND_MISSING_PID pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("sched_getaffinity:MISALIGNED_AFFINITY_SIZE_AND_UNWRITABLE_AFFINITY", syscall(SYS_sched_getaffinity, 0, 1, (void *)1), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-sched_getaffinity.raw-differential MISALIGNED_AFFINITY_SIZE_AND_UNWRITABLE_AFFINITY pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("sched_getaffinity:MISSING_PID_AND_UNWRITABLE_AFFINITY", syscall(SYS_sched_getaffinity, 0x7fffffff, sizeof(scratch), (void *)1), ESRCH, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-sched_getaffinity.raw-differential MISSING_PID_AND_UNWRITABLE_AFFINITY pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-sched_getaffinity.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-sched_getaffinity.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-getcpu.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("getcpu:UNWRITABLE_CPU", syscall(SYS_getcpu, (void *)1, NULL, NULL), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-getcpu.raw-differential UNWRITABLE_CPU pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-getcpu.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-getcpu.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-sched_getparam.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("sched_getparam:NULL_SCHED_PARAM", syscall(SYS_sched_getparam, 0, NULL), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-sched_getparam.raw-differential NULL_SCHED_PARAM pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("sched_getparam:MISSING_PID", syscall(SYS_sched_getparam, 0x7fffffff, scratch), ESRCH, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-sched_getparam.raw-differential MISSING_PID pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("sched_getparam:UNWRITABLE_SCHED_PARAM", syscall(SYS_sched_getparam, 0, (void *)1), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-sched_getparam.raw-differential UNWRITABLE_SCHED_PARAM pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("sched_getparam:NULL_SCHED_PARAM_AND_MISSING_PID", syscall(SYS_sched_getparam, 0x7fffffff, NULL), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-sched_getparam.raw-differential NULL_SCHED_PARAM_AND_MISSING_PID pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("sched_getparam:MISSING_PID_AND_UNWRITABLE_SCHED_PARAM", syscall(SYS_sched_getparam, 0x7fffffff, (void *)1), ESRCH, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-sched_getparam.raw-differential MISSING_PID_AND_UNWRITABLE_SCHED_PARAM pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-sched_getparam.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-sched_getparam.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-sched_getscheduler.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("sched_getscheduler:NEGATIVE_PID", syscall(SYS_sched_getscheduler, -1), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-sched_getscheduler.raw-differential NEGATIVE_PID pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("sched_getscheduler:MISSING_PID", syscall(SYS_sched_getscheduler, 0x7fffffff), ESRCH, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-sched_getscheduler.raw-differential MISSING_PID pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-sched_getscheduler.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-sched_getscheduler.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-sched_rr_get_interval.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("sched_rr_get_interval:NEGATIVE_PID", syscall(SYS_sched_rr_get_interval, -1, scratch), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-sched_rr_get_interval.raw-differential NEGATIVE_PID pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("sched_rr_get_interval:MISSING_PID", syscall(SYS_sched_rr_get_interval, 0x7fffffff, scratch), ESRCH, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-sched_rr_get_interval.raw-differential MISSING_PID pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("sched_rr_get_interval:UNWRITABLE_INTERVAL", syscall(SYS_sched_rr_get_interval, 0, (void *)1), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-sched_rr_get_interval.raw-differential UNWRITABLE_INTERVAL pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("sched_rr_get_interval:NEGATIVE_PID_AND_UNWRITABLE_INTERVAL", syscall(SYS_sched_rr_get_interval, -1, (void *)1), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-sched_rr_get_interval.raw-differential NEGATIVE_PID_AND_UNWRITABLE_INTERVAL pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("sched_rr_get_interval:MISSING_PID_AND_UNWRITABLE_INTERVAL", syscall(SYS_sched_rr_get_interval, 0x7fffffff, (void *)1), ESRCH, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-sched_rr_get_interval.raw-differential MISSING_PID_AND_UNWRITABLE_INTERVAL pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-sched_rr_get_interval.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-sched_rr_get_interval.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-sched_get_priority_max.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("sched_get_priority_max:UNSUPPORTED_SCHED_POLICY", syscall(SYS_sched_get_priority_max, 0x7fffffff), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-sched_get_priority_max.raw-differential UNSUPPORTED_SCHED_POLICY pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-sched_get_priority_max.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-sched_get_priority_max.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-sched_get_priority_min.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("sched_get_priority_min:UNSUPPORTED_SCHED_POLICY", syscall(SYS_sched_get_priority_min, 0x7fffffff), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-sched_get_priority_min.raw-differential UNSUPPORTED_SCHED_POLICY pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-sched_get_priority_min.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-sched_get_priority_min.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-getpriority.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("getpriority:INVALID_PRIORITY_SELECTOR", syscall(SYS_getpriority, 3, 0), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-getpriority.raw-differential INVALID_PRIORITY_SELECTOR pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("getpriority:MISSING_PRIORITY_PID", syscall(SYS_getpriority, 0, 0x7fffffff), ESRCH, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-getpriority.raw-differential MISSING_PRIORITY_PID pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("getpriority:INVALID_PRIORITY_SELECTOR_AND_MISSING_PRIORITY_PID", syscall(SYS_getpriority, 3, 0x7fffffff), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-getpriority.raw-differential INVALID_PRIORITY_SELECTOR_AND_MISSING_PRIORITY_PID pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-getpriority.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-getpriority.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-clock_nanosleep.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("clock_nanosleep:INVALID_CLOCK", syscall(SYS_clock_nanosleep, 0x7fffffff, 0, zero_time, NULL), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-clock_nanosleep.raw-differential INVALID_CLOCK pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("clock_nanosleep:UNSLEEPABLE_CLOCK", syscall(SYS_clock_nanosleep, 4, 0, zero_time, NULL), EOPNOTSUPP, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-clock_nanosleep.raw-differential UNSLEEPABLE_CLOCK pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("clock_nanosleep:UNREADABLE_SLEEP", syscall(SYS_clock_nanosleep, 1, 0, (void *)1, NULL), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-clock_nanosleep.raw-differential UNREADABLE_SLEEP pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("clock_nanosleep:INVALID_SLEEP", syscall(SYS_clock_nanosleep, 1, 0, invalid_nsec, NULL), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-clock_nanosleep.raw-differential INVALID_SLEEP pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("clock_nanosleep:INVALID_CLOCK_AND_UNREADABLE_SLEEP", syscall(SYS_clock_nanosleep, 0x7fffffff, 0, (void *)1, NULL), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-clock_nanosleep.raw-differential INVALID_CLOCK_AND_UNREADABLE_SLEEP pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("clock_nanosleep:UNSLEEPABLE_CLOCK_AND_UNREADABLE_SLEEP", syscall(SYS_clock_nanosleep, 4, 0, (void *)1, NULL), EOPNOTSUPP, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-clock_nanosleep.raw-differential UNSLEEPABLE_CLOCK_AND_UNREADABLE_SLEEP pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("clock_nanosleep:UNSLEEPABLE_CLOCK_AND_INVALID_SLEEP", syscall(SYS_clock_nanosleep, 4, 0, invalid_nsec, NULL), EOPNOTSUPP, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-clock_nanosleep.raw-differential UNSLEEPABLE_CLOCK_AND_INVALID_SLEEP pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-clock_nanosleep.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-clock_nanosleep.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-sched_getattr.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("sched_getattr:MISSING_SCHED_ATTRS", syscall(SYS_sched_getattr, 0, NULL, 48, 0), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-sched_getattr.raw-differential MISSING_SCHED_ATTRS pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("sched_getattr:MISSING_PID", syscall(SYS_sched_getattr, 0x7fffffff, scratch, 48, 0), ESRCH, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-sched_getattr.raw-differential MISSING_PID pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("sched_getattr:UNWRITABLE_SCHED_ATTRS", syscall(SYS_sched_getattr, 0, (void *)1, 48, 0), EFAULT, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-sched_getattr.raw-differential UNWRITABLE_SCHED_ATTRS pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("sched_getattr:MISSING_SCHED_ATTRS_AND_MISSING_PID", syscall(SYS_sched_getattr, 0x7fffffff, NULL, 48, 0), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-sched_getattr.raw-differential MISSING_SCHED_ATTRS_AND_MISSING_PID pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("sched_getattr:MISSING_PID_AND_UNWRITABLE_SCHED_ATTRS", syscall(SYS_sched_getattr, 0x7fffffff, (void *)1, 48, 0), ESRCH, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-sched_getattr.raw-differential MISSING_PID_AND_UNWRITABLE_SCHED_ATTRS pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-sched_getattr.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-sched_getattr.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-getpgid.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("getpgid:MISSING_PID", syscall(SYS_getpgid, 0x7fffffff), ESRCH, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-getpgid.raw-differential MISSING_PID pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-getpgid.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-getpgid.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-getsid.raw-differential");
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("getsid:MISSING_PID", syscall(SYS_getsid, 0x7fffffff), ESRCH, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-getsid.raw-differential MISSING_PID pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-getsid.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-getsid.raw-differential pass");
    case_failed = 0;
    puts("THEKERNEL_ABI_CASE priority-wait4.raw-differential");
    {
        pid_t child_pid = fixture_child();
        if (child_pid < 0) return 1;
        if (prepare_fds(0)) return 1;
        errno = 0;
        if (check_result("wait4:INVALID_WAIT_OPTIONS", syscall(SYS_wait4, child_pid, NULL, 0x11, NULL), EINVAL, 0))
            case_failed = 1;
        else
            puts("THEKERNEL_ABI_ASSERT priority-wait4.raw-differential INVALID_WAIT_OPTIONS pass");
        if (restore_fds()) return 1;
        if (reap_child(child_pid)) return 1;
    }
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("wait4:MINIMUM_WAIT_PID", syscall(SYS_wait4, (-2147483647 - 1), NULL, 1, NULL), ESRCH, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-wait4.raw-differential MINIMUM_WAIT_PID pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("wait4:ABSENT_WAIT_PID", syscall(SYS_wait4, 0x7fffffff, NULL, 1, NULL), ECHILD, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-wait4.raw-differential ABSENT_WAIT_PID pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("wait4:INVALID_WAIT_OPTIONS_AND_MINIMUM_WAIT_PID", syscall(SYS_wait4, (-2147483647 - 1), NULL, 0x11, NULL), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-wait4.raw-differential INVALID_WAIT_OPTIONS_AND_MINIMUM_WAIT_PID pass");
    if (restore_fds()) return 1;
    if (prepare_fds(0)) return 1;
    errno = 0;
    if (check_result("wait4:INVALID_WAIT_OPTIONS_AND_ABSENT_WAIT_PID", syscall(SYS_wait4, 0x7fffffff, NULL, 0x11, NULL), EINVAL, 0))
        case_failed = 1;
    else
        puts("THEKERNEL_ABI_ASSERT priority-wait4.raw-differential INVALID_WAIT_OPTIONS_AND_ABSENT_WAIT_PID pass");
    if (restore_fds()) return 1;
    if (case_failed) {
        puts("THEKERNEL_ABI_RESULT priority-wait4.raw-differential fail");
        failed = 1;
    } else
        puts("THEKERNEL_ABI_RESULT priority-wait4.raw-differential pass");
    puts("THEKERNEL_ERRNO_COMPLETE");
    if (failed) return 1;
    puts("THEKERNEL_ERRNO_PRIORITY_OK");
    return 0;
}
