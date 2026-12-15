"""Execute the structured portable ABI contracts on two equivalent guests.

This finite contract set is not an audit of the entire Linux syscall table.
"""
from __future__ import annotations

from collections import Counter
from dataclasses import dataclass
import os
import math
from pathlib import Path
import re
import shutil
import tempfile

from tools.product_state import validate_storage
from .boot_artifacts import validate_linux_boot, validate_linux_esp_kernel, validate_thekernel_esp_kernel
from .kernel_benchmark import BenchmarkTarget, SHELL_MARKER
from .model import Interaction, RunLimits
from .runner import RunConfig, RunnerError, run

COMPLETE_MARKER = "THEKERNEL_ABI_EXIT_ZERO"
# Explicit expectations prevent an accidentally deleted guest assertion from
# reducing acceptance coverage. Keep these aligned with tests/guest/portable.
CONTRACTS = {
    "sysfs": ("raw-differential", "pass", "OPERATION_NAME_ADMISSION CATALOG_ROUNDTRIP_AND_COPYOUT"),
    "kexec_file_load": ("raw-differential", "pass", "FLAGS_FD_COMMAND_ORDER EMPTY_IMAGE_REJECTION CAPABILITY_BEFORE_ARGUMENTS"),
    "map_shadow_stack": ("raw-differential", "pass", "SUPPORTED_ARGUMENT_ORDER SUPPORTED_TOKEN_WRITE_PROTECTION_TEARDOWN"),
    "seccomp": ("raw-differential", "pass", "QUERY_ADMISSION_AND_LAYOUT CHILD_FILTER_ERRNO_AND_PARENT_ISOLATION"),
    "userfaultfd": ("raw-differential", "pass", "USER_MODE_FLAGS_AND_API_STATE RANGE_REGISTER_UNREGISTER_TEARDOWN"),
    "bpf": ("raw-differential", "pass", "ATTRIBUTE_BEFORE_COMMAND ARRAY_VALUE_FD_LIFETIME"),
    "perf_event_open": ("raw-differential", "pass", "FLAGS_COPY_SIZE_FEEDBACK SOFTWARE_COUNTER_STATE_AND_TEARDOWN"),
    "mremap": ("raw-differential", "pass", "GEOMETRY_FLAGS_PRESERVE_SOURCE SHRINK_PREFIX_AND_UNMAP FIXED_MOVE_GROWTH_AND_TEARDOWN"),
    "remap_file_pages": ("raw-differential", "pass", "PROT_RANGE_SHARED_ADMISSION PAGE_ROUNDING_SHARED_OFFSET"),
    "munlockall": ("raw-differential", "pass", "LOCK_ACCOUNTING_AND_MAPPING_PRESERVED"),
    "memfd_secret": ("raw-differential", "pass", "FLAGS_SIZE_AND_SHARED_ONLY ZEROED_MAPPING_RETAINS_FILE"),
    "pkey_alloc": ("raw-differential", "pass", "FLAGS_RIGHTS_AND_FEATURE_STATE"),
    "pkey_mprotect": ("raw-differential", "pass", "GEOMETRY_AND_MINUS_ONE_KEY FEATURE_MATCHED_PROTECTION"),
    "pkey_free": ("raw-differential", "pass", "INVALID_AND_ALLOCATED_KEY_LIFETIME DEFAULT_KEY_RELEASE_AND_REUSE"),
    "sched_yield": ("raw-differential", "pass", "ZERO_RETURN_SAME_TASK"),
    "kcmp": ("raw-differential", "pass", "LOOKUP_TYPE_FD_ORDER OFD_IDENTITY_AND_SELF_RESOURCES"),
    "uprobe": ("raw-differential", "pass", "EXTERNAL_CALL_ENXIO"),
    "uretprobe": ("raw-differential", "pass", "EXTERNAL_CALL_SIGILL"),
    "acct": ("raw-differential", "pass", "CAPABILITY_BEFORE_PATH"),
    "vhangup": ("raw-differential", "pass", "CAPABILITY_BEFORE_TERMINAL"),
    "chroot": ("raw-differential", "pass", "PATH_BEFORE_CAPABILITY"),
    "set_robust_list": ("raw-differential", "pass", "SIZE_REJECTION_PRESERVES_STATE POINTER_ONLY_PUBLICATION"),
    "get_robust_list": ("raw-differential", "pass", "LOOKUP_LENGTH_HEAD_ORDER CURRENT_AND_EXPLICIT_TID"),
    "exit": ("raw-differential", "pass", "LIST_OWNER_DIED_AND_STATUS PENDING_OWNER_DIED_AND_STATUS"),
    "poll": ("raw-differential", "pass", "COUNT_BEFORE_COPY NEGATIVE_INVALID_READY"),
    "ppoll": ("raw-differential", "pass", "TIMEOUT_MASK_ORDER COUNT_BEFORE_COPY NEGATIVE_INVALID_READY MASK_RESTORED"),
    "select": ("raw-differential", "pass", "TIMEOUT_NFDS_COPY_ORDER READY_SET_AND_TIMEOUT"),
    "pselect6": ("raw-differential", "pass", "ARGPACK_TIMEOUT_MASK_ORDER READY_SET_MASK_RESTORED"),
    "epoll_create": ("raw-differential", "pass", "SIZE_AND_FD_FLAGS"),
    "epoll_create1": ("raw-differential", "pass", "FLAGS_AND_CLOEXEC"),
    "epoll_wait": ("raw-differential", "pass", "FD_COUNT_RANGE_TYPE_ORDER EMPTY_DEFERS_COPYOUT READY_RECORD_AND_RETRY"),
    "epoll_pwait": ("raw-differential", "pass", "MASK_BEFORE_FD FD_COUNT_RANGE_TYPE_ORDER EMPTY_DEFERS_COPYOUT READY_RECORD_AND_RETRY"),
    "epoll_pwait2": ("raw-differential", "pass", "TIMEOUT_BEFORE_MASK MASK_BEFORE_FD FD_COUNT_RANGE_TYPE_ORDER EMPTY_DEFERS_COPYOUT READY_RECORD_AND_RETRY"),
    "stat": ("raw-differential", "pass", "FOLLOW_SYMLINK_METADATA PATH_BEFORE_COPYOUT"),
    "lstat": ("raw-differential", "pass", "NOFOLLOW_SYMLINK_METADATA PATH_BEFORE_COPYOUT"),
    "fstat": ("raw-differential", "pass", "FD_BEFORE_COPYOUT RETAINED_INODE_METADATA FILE_STATE_PRESERVED"),
    "statfs": ("raw-differential", "pass", "EXT4_PATH_GEOMETRY PATH_BEFORE_COPYOUT"),
    "fstatfs": ("raw-differential", "pass", "EXT4_RETAINED_FD_GEOMETRY FD_BEFORE_COPYOUT TEARDOWN"),
    "listns": ("raw-differential", "pass", "current-eight-ordered nsfs-id-matches-list current-owner-filter type-and-cursor max-cursor-wrap end-cursor-before-output unknown-owner flags-before-count count-before-output bad-range-before-request size-min size-max spare1 spare2 unknown-mask zero-tail nonzero-tail partial-output-fault partial-output-prefix nonzero-tail-before-fault zero-tail-then-fault nsfd-retains-dead-task-namespace closed-nsfd-releases-namespace unprivileged-current-only unprivileged-type-filter unprivileged-owner-filter unprivileged-invisible-cursor pid-for-children-keeps-global-visibility nested-pid-root-current-only nested-pid-root-type-filter nested-pid-root-owner-filter nested-pid-root-invisible-cursor"),
    "tty-job-control": ("portable-differential", "pass", "AUTO_CTTY_NOCTTY SIGTTIN_SIGTTOU PTPEER_PACKET_HANGUP"),
    "tty-termios": ("portable-differential", "pass", "PYREPL_PREPARE_RESTORE CBREAK_SIGINT_FLUSH NOFLSH_PRESERVES_INPUT RAW_ESCAPE_CR_BYTES WINSIZE_SIGWINCH_NOOP"),
    "unix-write-credentials": ("raw-differential", "pass", "UNIX_SOCKET_IDENTITY PEER_PID_EFFECTIVE_IDS WRITE_SENDER_PID_REAL_IDS WRITEV_SENDER_PID_REAL_IDS SENDMSG_SENDER_PID_REAL_IDS CHILD_EXIT_CLEAN REAL_EFFECTIVE_IDS RIGHTS_RECEIVER_LIFETIME"),
    "eventfd": ("portable-differential", "pass", "LEGACY_FLAGS IO_ERRNO_STATE COUNTER_POLL SEMAPHORE CLOEXEC_TEARDOWN"),
    "creat": ("raw-differential", "pass", "PROVIDER_EXT4 CREATE_UMASK_STATUS TRUNCATE_EXISTING BAD_PATH_EFAULT TEARDOWN"),
    "time": ("raw-differential", "pass", "NULL_EPOCH_ERRNO UNALIGNED_EIGHT_BYTES CROSS_WRITABLE_PAGE EFAULT_COPYOUT REALTIME_BRACKET"),
    "umask": ("raw-differential", "pass", "PROVIDER_EXT4 MASK_AND_CREATE FORK_COPIES_FS CLONE_FS_SHARES UNSHARE_FS_SEPARATES EXEC_PRESERVES_FS"),
    "native-ni": ("fixed-slots", "enosys", "NR_134_USELIB NR_156_SYSCTL NR_174_CREATE_MODULE NR_177_GET_KERNEL_SYMS NR_178_QUERY_MODULE NR_180_NFSSERVCTL NR_181_GETPMSG NR_182_PUTPMSG NR_183_AFS_SYSCALL NR_184_TUXCALL NR_185_SECURITY NR_205_SET_THREAD_AREA NR_211_GET_THREAD_AREA NR_212_LOOKUP_DCOOKIE NR_214_EPOLL_CTL_OLD NR_215_EPOLL_WAIT_OLD NR_236_VSERVER OUT_OF_RANGE_1024"),
}

CONTRACTS.update({
    "setxattrat": ("raw-differential", "pass", "CREATE_REPLACE_EMPTY_PATH FIFO_USER_EPERM VALIDATION_ORDER"),
    "getxattrat": ("raw-differential", "pass", "PROBE_RANGE_VALUE FIFO_USER_ENODATA VALIDATION_ORDER"),
    "listxattrat": ("raw-differential", "pass", "PROBE_RANGE_NAMES VALIDATION_ORDER"),
    "removexattrat": ("raw-differential", "pass", "REMOVE_ABSENT_STATE FIFO_USER_EPERM VALIDATION_ORDER"),
    "file-getattr": ("raw-differential", "pass", "ALLOCATED_EXTENT_FIELDS_ZERO GET_EMPTY_PATH_ZERO_TAIL VALIDATION_ORDER"),
    "file-setattr": ("raw-differential", "pass", "NODUMP_IGNORES_INPUT_NEXTENTS EXT4_IGNORES_UNFLAGGED_HINTS ERRORS_PRESERVE_STATE RESTORE"),
    "xattr-classic": ("raw-differential", "pass", "SET_GET_CREATE_REPLACE_RULES FD_AND_PATH_VARIANTS_AGREE REMOVE_AND_EMPTY_LIST FIFO_AND_SYMLINK_NAMESPACE_RULES"),
    "open-tree-attr": ("raw-differential", "pass", "CLONE_CLOEXEC_DIRECTORY READONLY_CLONE_SOURCE_UNCHANGED VALIDATION_ORDER"),
})
CONTRACTS.update({
    "mprotect": ("raw-differential", "pass", "HOLE_COMMITS_PREFIX_ONLY VALIDATION_RESTORE PROT_NONE_FORK_UNMAP_REUSE"),
    "munmap": ("raw-differential", "pass", "HOLE_NEIGHBORS_IDEMPOTENT VALIDATION_PRESERVES_NEIGHBORS SHARED_ANON_PARTIAL_UNMAP"),
    "mincore": ("raw-differential", "pass", "TOUCHED_RESIDENCY_EXACT_OUTPUT VALIDATION_ORDER FILE_PAGE_RESIDENCY SHARED_MSYNC_FSYNC_REDIRTY LOCKED_SHARED_FSYNC"),
    "process-vm-readv": ("raw-differential", "pass", "EXACT_COPY REMOTE_FAULT_PREFIX VALIDATION_EMPTY_LOCAL REMOTE_CONTENT_CONFIRMED PERMISSION_EPERM"),
    "process-vm-writev": ("raw-differential", "pass", "EXACT_COPY REMOTE_FAULT_PREFIX VALIDATION_EMPTY_LOCAL REMOTE_CONTENT_CONFIRMED PERMISSION_EPERM"),
    "mseal": ("raw-differential", "pass", "VALIDATION_AND_MAPPING_SEAL DISCARD_RESPECTS_WRITE_PERMISSION"),
})
CONTRACTS.update({
    "network_bind": ("raw-differential", "pass", "IPV4_OVERLONG_EINVAL IPV4_STORAGE_BOUNDARY IPV6_OVERLONG_EINVAL IOCTL_FLAGS_PRIVATE_UP_DOWN_AUTHORITY IOCTL_FLAGS_OUTER_UNCHANGED"),
    "network_connect": ("raw-differential", "pass", "IPV6_OVERLONG_EINVAL IPV4_OVERLONG_EINVAL NETLINK_SOCKET NETLINK_KERNEL_CONNECT NETLINK_AUTOBIND NETLINK_DISCONNECT NETLINK_DISCONNECTED_PEER NETLINK_BAD_FAMILY TCP_CLOSE_QUEUED"),
    "network_getpeername": ("raw-differential", "pass", "NETLINK_UNCONNECTED_ZERO NETLINK_CONNECTED_ZERO NETLINK_PEER_POLICY NETLINK_PEER_STATE NETLINK_PEER_RESET NETLINK_TRUNCATED_LENGTH"),
    "network_sendto": ("raw-differential", "pass", "IPV4_OVERLONG_EINVAL IPV6_OVERLONG_EINVAL UDP4_ERROR_QUEUE UDP6_ERROR_QUEUE"),
})
CONTRACTS.update({
    "rt_tgsigqueueinfo": ("raw-differential", "pass", "COPY_BEFORE_INVALID_IDS INVALID_IDS_BEFORE_CODE COPY_BEFORE_INVALID_SIGNO"),
    "restart_syscall": ("raw-differential", "pass", "NO_PENDING_BLOCK_EINTR"),
    "rt_sigaction": ("raw-differential", "pass", "SIZE_BEFORE_COPY COPY_BEFORE_SIGNO INVALID_REPLACEMENT KILL_STOP_QUERY COMMIT_BEFORE_OLD_COPY"),
    "sigaltstack": ("raw-differential", "pass", "COMMIT_BEFORE_OLD_COPY BAD_NEW_PRESERVES ACCEPT_ONSTACK WRAPPING_GEOMETRY_STORED DISABLE_AUTODISARM OVERLAPPING_INPUT_OUTPUT INVALID_FLAGS_BEFORE_OLD_COPY"),
})
CONTRACTS.update({
    "access": ("raw-differential", "pass", "MODE_BEFORE_PATH EXISTS_FLAGS"),
    "faccessat": ("raw-differential", "pass", "MODE_BEFORE_PATH EXISTS_FLAGS"),
    "faccessat2": ("raw-differential", "pass", "MODE_BEFORE_PATH EXISTS_FLAGS"),
    "newfstatat": ("raw-differential", "pass", "PATH_FLAG_ORDER EMPTY_FD_IDENTITY NO_AUTOMOUNT_SYNC_FLAGS MAPPED_INODE_DAC_OVERRIDE MAPPED_USERNS_CHROOT MAPPED_INODE_CHOWN CALLER_NAMESPACE_STAT_IDS WHITEOUT_MKNOD"),
    "statx": ("raw-differential", "pass", "EXTENSIBLE_MASK_VALIDATION EMPTY_FD_IDENTITY PROVIDER_OPTIONAL_FIELDS EXT4_OPTIONAL_FIELDS"),
})
CONTRACTS.update({
    "flock": ("raw-differential", "pass", "MANDATORY_BEFORE_FD_COMMAND COMMAND_BEFORE_FD VALID_COMMAND_BAD_FD"),
    "utimensat": ("raw-differential", "pass", "OMIT_BEFORE_PATH_FLAGS_FD COPY_BEFORE_FLAGS"),
    "fallocate": ("raw-differential", "pass", "FIFO_ESPIPE ACCESS_BEFORE_TYPE MODE_BEFORE_ACCESS_TYPE GEOMETRY_BEFORE_TYPE SOCKET_ENODEV"),
    "readahead": ("raw-differential", "pass", "PIDFD_EINVAL FD_BEFORE_OFFSET READ_PIPE_EINVAL ACCESS_BEFORE_TYPE_OFFSET PATH_FD_EBADF"),
})
CONTRACTS.update({
    "utime": ("raw-differential", "pass", "TIMES_EFAULT_BEFORE_PATH EXPLICIT_SECONDS_NANOS_ZERO MISSING_PATH_ENOENT NULL_TIMES_SETS_NOW SYMLINK_FOLLOWS_TARGET TOUCH_MAY_WRITE EXPLICIT_TIMES_OWNER_ONLY TOUCH_WITHOUT_WRITE_EACCES"),
    "utimes": ("raw-differential", "pass", "TIMES_EFAULT_BEFORE_PATH USEC_RANGE_BEFORE_PATH NEGATIVE_USEC_EINVAL SPECIAL_VALUES_REJECTED MICROSECOND_PRECISION NULL_TIMES_SETS_NOW NULL_TIMES_MISSING_PATH_ENOENT PARTIAL_FAULT_LEAVES_TIMES"),
    "futimesat": ("raw-differential", "pass", "TIMES_EFAULT_BEFORE_FD USEC_RANGE_BEFORE_FD NULL_PATH_BAD_FD_EBADF AT_FDCWD_NULL_PATH_EFAULT NULL_PATH_OPATH_FD_EBADF FD_FORM_MICROSECOND_PRECISION FD_FORM_NULL_TIMES_NOW PSEUDO_INODE_DESCRIPTOR_FORM RELATIVE_PATH_TO_FD RELATIVE_MISSING_ENOENT BAD_DIRFD_EBADF EMPTY_PATH_ENOENT UNLINKED_FD_FORM_OK"),
    "fchmodat2": ("raw-differential", "pass", "FLAGS_BEFORE_PATH FLAGS_MASK_BEFORE_NULL_PATH EMPTY_PATH_WITHOUT_FLAG_ENOENT EMPTY_PATH_BAD_FD_EBADF NULL_PATH_EFAULT EMPTY_PATH_OPATH_FD_COMMITS_MODE NAMED_PATH_WITH_EMPTY_FLAG_COMMITS_MODE MODE_BITS_VERBATIM SYMLINK_NOFOLLOW_EOPNOTSUPP NOFOLLOW_REGULAR_COMMITS NONOWNER_EPERM DIRECTORY_STICKY_BITS"),
    "sync_file_range": ("raw-differential", "pass", "FD_BEFORE_FLAGS OPATH_FD_EBADF FLAGS_BEFORE_TYPE OFFSET_SIGN_BEFORE_TYPE LENGTH_SIGN_BEFORE_TYPE WRAPPING_END_EINVAL FIFO_ESPIPE SOCKET_ESPIPE REGULAR_RANGE_OK ALL_FLAGS_ACCEPTED EOF_FROM_LLONG_MAX_OK READONLY_DESCRIPTION_OK DIRECTORY_OK HINT_PRESERVES_CONTENT"),
    "cachestat": ("raw-differential", "pass", "FD_BEFORE_RANGE_COPY OPATH_FD_EBADF RANGE_COPY_BEFORE_FLAGS FLAGS_EINVAL FLAGS_BEFORE_COPYOUT COPYOUT_EFAULT ADMISSION_BEFORE_FLAGS ANONYMOUS_PIPE_READ_END_OK SOCKET_QUERY_OK DIRECTORY_QUERY_OK EMPTY_RANGE_COUNTERS_ZERO COUNTER_INVARIANTS UNALIGNED_AND_40_BYTE_COPYOUT HUGETLBFS_EOPNOTSUPP"),
    "sync": ("raw-differential", "pass", "IGNORES_ARGUMENTS DATA_VISIBLE_AFTER_SYNC"),
    "inotify_init": ("raw-differential", "pass", "INIT_FD_SHAPE INIT_IGNORES_EXTRA_ARGS INIT_INSTANCE_INDEPENDENT"),
    "inotify_init1": ("raw-differential", "pass", "FLAG_MASK_EINVAL FLAG_STATUS_REPORTED EMPTY_QUEUE_EAGAIN NONBLOCK_CLOEXEC_COMBINED"),
    "inotify_rm_watch": ("raw-differential", "pass", "FD_BEFORE_WD UNKNOWN_WD_EINVAL INSTANCE_LOCAL_WD REMOVE_QUEUES_IGNORED PATH_FD_REJECTED"),
    "signalfd": ("raw-differential", "pass", "SIZEMASK_EINVAL COPY_BEFORE_FD FD_ADMISSION CREATE_STATUS_AND_RECORD_SIZE UPDATE_RETURNS_FD MASK_SELECTS_SIGNAL PENDING_RECORD_DELIVERED PATH_FD_REJECTED"),
    "io_pgetevents": ("raw-differential", "pass", "TIMEOUT_COPY_BEFORE_SIGSET SIGSET_COPY_ORDER NULL_SIGMASK_ANY_SIZE NR_AND_CONTEXT_EINVAL MASK_RESTORED EVENT_DELIVERED_WITH_SIGSET"),
    "rseq": ("raw-differential", "pass", "FLAG_ADMISSION LENGTH_AND_ALIGNMENT REGISTRATION_INITIALIZES_AREA REREGISTER_VERDICTS UNREGISTER_MATCHES_REGISTRATION UNREGISTER_RESETS_FIELDS UNREGISTER_NOT_REGISTERED FORK_INHERITS_REGISTRATION CLONE_VM_CLEARS_REGISTRATION OUTSIDE_WINDOW_CLEARS_WITHOUT_ABORT_SIGNATURE SLICE_DISABLED_PROFILE"),
})

CONTRACTS.update({
    "close-range": ("raw-differential", "pass", "FLAGS_MASK_EINVAL RANGE_ORDER_EINVAL GAP_TOLERATED INCLUSIVE_ENDPOINTS BEYOND_TABLE_OK CLOEXEC_MARKS_WITHOUT_CLOSING CLOEXEC_OUTSIDE_UNTOUCHED CLOEXEC_STALE_BIT_CLEARED_ON_ALLOC UNSHARE_CLOEXEC_KEEPS_FDS SHARED_TABLE_CLOSE_VISIBLE UNSHARE_ISOLATES CLOEXEC_APPLIED_ACROSS_EXEC FULL_RANGE_CLOSES_OPEN_FDS"),
    "legacy-open": ("raw-differential", "pass", "UNKNOWN_BITS_AND_NATIVE_LARGEFILE EMPTY_FILE_INDEPENDENT_OFD EMPTY_DIRECTORY_INDEPENDENT_OFD EMPTY_CWD_AND_TYPE_ERRORS EMPTY_TMPFILE_DIRECTORY"),
    "openat2": ("raw-differential", "pass", "SIZE_GATE_BEFORE_COPY PADDING_ZERO_ACCEPTED PADDING_NONZERO_E2BIG TAIL_ZERO_CHECK_BEFORE_HEAD_COPY HOW_FAULT_EFAULT FLAGS_MASK_EINVAL RESOLVE_MASK_EINVAL BENEATH_IN_ROOT_EINVAL MODE_VALIDATION_EINVAL DIRECTORY_CREATE_EINVAL TMPFILE_ADMISSION_EINVAL PATH_FLAG_MASK_EINVAL CACHED_MUTATION_EAGAIN_BEFORE_PATH SUCCESS_FLAG_SHAPE CREATE_MODE_EFFECT EMPTYPATH_FLAG_ACCEPTED EMPTYPATH_EMPTY_PATH_OPENS_DIRFD EMPTYPATH_EMPTY_FILE_OFD EMPTYPATH_SYMLINK_IDENTITY NO_SYMLINKS_ELOOP NO_MAGICLINKS_ELOOP BENEATH_ABSOLUTE_EXDEV IN_ROOT_ABSOLUTE_SCOPED"),
    "name-to-handle-at": ("raw-differential", "pass", "FLAG_MASK_EINVAL PATH_BEFORE_HANDLE_EFAULT NAME_FAULT_EFAULT NULL_HANDLE_EFAULT OVER_MAX_EINVAL MAX_SIZE_ACCEPTED PROBE_EOVERFLOW_HEADER MNT_ID_WRITE_WIDTH EMPTY_PATH_FLAG DANGLING_SYMLINK_RULES UNSUPPORTED_FS_EOPNOTSUPP FID_HANDLE_ON_UNEXPORTABLE_FS"),
    "open-by-handle-at": ("raw-differential", "pass", "HEADER_BEFORE_FD_EFAULT ZERO_BYTES_EINVAL OVER_MAX_EINVAL NEGATIVE_TYPE_EINVAL UNKNOWN_TYPE_FLAGS_EINVAL BAD_FD_EBADF O_PATH_MOUNT_FD_EBADF BODY_FAULT_EFAULT EPERM_WITHOUT_DAC_SEARCH ROUND_TRIP_IDENTITY CLOEXEC_RESULT_FLAG TYPE_DIR_ONLY_REJECTS_FILE TYPE_USER_FLAGS_MASKED SYMLINK_HANDLE_ELOOP ESTALE_AFTER_UNLINK UNEXPORTABLE_MOUNT_FD_ESTALE"),
    "pidfd-open": ("raw-differential", "pass", "FLAGS_BEFORE_LOOKUP NONPOSITIVE_EINVAL UNKNOWN_PID_ESRCH CLOEXEC_AND_RDWR_FLAGS READ_WRITE_EINVAL NONBLOCK_F_GETFL THREAD_F_GETFL NONLEADER_PIDFD_ENOENT NONLEADER_THREAD_PIDFD_OK ZOMBIE_PIDFD_POLL_READY REAPED_PIDFD_ESRCH"),
    "pidfd-getfd": ("raw-differential", "pass", "FLAGS_BEFORE_FD_LOOKUP NON_PIDFD_EBADF SELF_PIDFD_TRANSFER RESULT_CLOEXEC SHARED_FILE_DESCRIPTION TARGET_FD_CLOSED_EBADF CHILD_TRANSFER FOREIGN_UID_EPERM ZOMBIE_TARGET_ESRCH"),
})

CONTRACTS.update({
    "inotify_add_watch": ("raw-differential", "pass", "FD_BEFORE_MASK_CONFLICT MASK_BITS_BEFORE_FD MASK_CONFLICT_BEFORE_PATH"),
    "signalfd4": ("raw-differential", "pass", "COPY_BEFORE_FLAGS_FD SIZE_BEFORE_COPY FLAGS_BEFORE_FD VALID_MASK_FLAGS_BAD_FD CREATE_UPDATE_NONBLOCK"),
    "timerfd_settime": ("raw-differential", "pass", "COPY_BEFORE_FLAGS_FD FLAGS_BEFORE_FD VALUE_BEFORE_FD VALID_VALUE_FLAGS_BAD_FD"),
    "mlock": ("raw-differential", "pass", "HOLE_COMMITS_PREFIX"),
    "mlock2": ("raw-differential", "pass", "HOLE_COMMITS_PREFIX"),
    "munlock": ("raw-differential", "pass", "HOLE_COMMITS_PREFIX"),
    "process-madvise": ("raw-differential", "pass", "PIDFD_SELF_IDENTIFIERS NON_PIDFD_EBADF SELF_DESTRUCTIVE_ADVICE"),
    "mlockall": ("raw-differential", "pass", "POPULATE_FAILURE_IGNORED"),
})
CONTRACTS.update({
    "sched_getaffinity": ("raw-differential", "pass", "get-affinity get-negative-pid get-unaligned-length get-low32-zero get-low32-length get-wrap-zero-before-pid get-pid-before-copy get-bad-pointer get-wrap-nonzero-length get-wrap-leaves-tail zombie-one-active-cpu zombie-fork zombie-wait-without-reap zombie-last-affinity zombie-copy-keeps-tail zombie-copy-fault zombie-length-before-copy zombie-repeat-wnowait zombie-repeat-affinity zombie-reap reaped-affinity-esrch"),
    "sched_setaffinity": ("raw-differential", "pass", "set-negative-pid set-low32-length set-low32-zero set-short-mask"),
    "getcpu": ("raw-differential", "pass", "getcpu-first-copy-fault getcpu-node-written-after-cpu-fault"),
    "sched_setparam": ("raw-differential", "pass", "setparam-negative-pid-before-copy setparam-null setparam-bad-pointer"),
    "sched_setscheduler": ("raw-differential", "pass", "setscheduler-negative-pid-before-copy setscheduler-negative-policy-before-copy setscheduler-positive-invalid-policy-after-copy setscheduler-null"),
    "sched_get_priority_max": ("raw-differential", "pass", "ext-priority-max"),
    "sched_get_priority_min": ("raw-differential", "pass", "ext-priority-min"),
})
CONTRACTS.update({
    "socket_msg.send_flags": ("raw-differential", "pass", "DONTROUTE_SENDTO CONFIRM_SENDTO COMBINED_SENDTO CONFIRM_SENDMSG DONTROUTE_SENDMSG EOR_SENDTO ZEROCOPY_SENDTO UNDEFINED_FLAG_SENDMSG FLAGGED_DATAGRAMS_DELIVERED OOB_SENDTO_STREAM_BYTES OOB_SENDMSG_STREAM_BYTES OOB_SENDTO_DATAGRAM_EOPNOTSUPP OOB_SENDTO_UNIX_STREAM_BYTES OOB_RECV_STREAM_EINVAL OOB_RECVMSG_STREAM_EINVAL OOB_RECV_DATAGRAM_IGNORED OOB_RECV_UNIX_DATAGRAM_EOPNOTSUPP OOB_RECV_UNIX_STREAM_EINVAL OOB_RECV_NETLINK_EOPNOTSUPP"),
    "socket_msg.tcp_more": ("raw-differential", "pass", "TCP_MORE_LISTENER TCP_MORE_HELPER TCP_MORE_CONNECT MORE_SEND MORE_SENDMSG UNCORK_SEND TCP_MORE_JOIN MORE_STREAM_DELIVERED"),
    "socket_msg.compat_flag": ("raw-differential", "pass", "SENDMSG_COMPAT_EINVAL SENDMSG_COMPAT_MORE_EINVAL RECVMSG_COMPAT_EINVAL SENDMMSG_COMPAT_EINVAL RECVMMSG_COMPAT_EINVAL SENDMSG_BADF SENDMMSG_BADF RECVMMSG_BADF SENDTO_COMPAT_ACCEPTED"),
    "socket_msg.waitall_stream": ("raw-differential", "pass", "STREAM_MERGE_PAIR STREAM_MERGE_WRITER STREAM_MERGE_TEN STREAM_MERGE_DONE STREAM_EOF_PAIR STREAM_EOF_WRITER STREAM_EOF_SHORT STREAM_EOF_ZERO STREAM_EOF_DONE STREAM_EMPTY_PAIR STREAM_EMPTY_EAGAIN"),
    "socket_msg.waitall_tcp": ("raw-differential", "pass", "TCP_WAITALL_LISTENER TCP_WAITALL_HELPER TCP_WAITALL_CONNECT TCP_MERGE_TEN TCP_EOF_ZERO TCP_WAITALL_DONE"),
    "socket_msg.waitall_datagram": ("raw-differential", "pass", "DATAGRAM_SENT DATAGRAM_SINGLE_RECORD DATAGRAM_SENT_AGAIN DATAGRAM_PEEK_RECORD"),
    "socket_msg.recvmmsg_deadline": ("raw-differential", "pass", "EMPTY_EAGAIN EMPTY_TIMEOUT_UNCHANGED QUEUE_TWO PARTIAL_BATCH_COUNT PARTIAL_BATCH_PAYLOADS PARTIAL_BATCH_REMAINING PAGE_SIZE GUARD_MAPPING GUARD_PROTECT GUARD_QUEUE GUARD_PARTIAL_COUNT GUARD_REMAINING_TIMEOUT GUARD_UNMAP MSG_LEN_MAPPING MSG_LEN_PROTECT MSG_LEN_QUEUE MSG_LEN_PARTIAL_COUNT MSG_LEN_REMAINING_TIMEOUT MSG_LEN_FAULT_CONSUMED MSG_LEN_UNMAP TIMEOUT_MAPPING TIMEOUT_PROTECT TIMEOUT_QUEUE READONLY_TIMEOUT_EFAULT READONLY_TIMEOUT_RECEIVE_COMMITTED TIMEOUT_UNMAP QUEUE_TWO_AGAIN ZERO_TIMEOUT_ONE_DATAGRAM ZERO_TIMEOUT_STORED QUEUE_INVALID NONNORMALIZED_TIMEOUT_EINVAL TIMEOUT_BEFORE_BADF ZERO_VLEN_NO_BATCH ZERO_VLEN_TIMEOUT_UNCHANGED OOB_RECVMMSG_STREAM_EINVAL"),
    "socket_msg.recvmmsg_waitforone": ("raw-differential", "pass", "WAITFORONE_QUEUED WAITFORONE_ONE_DATAGRAM"),
    "prctl-name": ("raw-differential", "pass", "NAME_BYTES STAT_COMM_RAW_BYTES"),
    "prctl-timing": ("raw-differential", "pass", "TIMING"),
    "prctl-auxv": ("raw-differential", "pass", "AUXV"),
    "prctl-timer-restore-ids": ("raw-differential", "pass", "RESTORE_IDS"),
    "prctl-cfi": ("raw-differential", "pass", "CFI"),
    "arch_prctl": ("raw-differential", "pass", "SEGMENT_BASE_EPERM"),
    "iopl": ("raw-differential", "pass", "LEVEL_AND_LOWERING"),
    "capset": ("raw-differential", "pass", "PID_BEFORE_COPY VERSION_ONLY_HEADER_BOUNDARY"),
    "move_pages": ("raw-differential", "pass", "EMPTY_REQUEST_AND_FLAGS STAT_NODE_VERDICTS"),
    "modify_ldt": ("raw-differential", "pass", "DEFAULT_LDT WRITE_RULES"),
    "setpgid": ("raw-differential", "pass", "CHILD_OWN_GROUP EXEC_EACCES"),
    "clone3": ("raw-differential", "pass", "FLAG_ADMISSION NEWTIME AUTOREAP EMPTY_MNTNS"),
    "epoll-membarrier": ("portable-differential", "pass", "EPOLLEXCLUSIVE_ADD_ADMISSION EPOLLEXCLUSIVE_ADD_BITS EPOLLEXCLUSIVE_MOD_BEFORE_LOOKUP EPOLLEXCLUSIVE_NESTED_EINVAL EPOLLEXCLUSIVE_DEL_IGNORES_MASK EPOLLMSG_INTEREST_ACCEPTED EPOLLWAKEUP_INTEREST_ACCEPTED MEMBARRIER_QUERY_MASK MEMBARRIER_FLAG_CPU_RULE MEMBARRIER_GLOBAL_COMMANDS MEMBARRIER_REGISTRATION_STATE MEMBARRIER_UNKNOWN_COMMAND RESTART_NO_BLOCK_EINTR NANOSLEEP_REM_WRITE_BACK NANOSLEEP_SA_RESTART_EINTR NANOSLEEP_RESTART_BLOCK_DEADLINE PPOLL_REMAINING_WRITE_BACK PPOLL_SA_RESTART_EINTR PPOLL_WITHOUT_RESTART_BLOCK SELECT_REMAINING_WRITE_BACK POLL_RESTART_BLOCK_DEADLINE EPOLLEXCLUSIVE_UNKNOWN_OP_EINVAL EPOLL_EVENT_COPY_BEFORE_FD_LOOKUP RESTART_POLL_HRTIMER_PERSIST_ACROSS_GETPID RESTART_INVALID_SLEEP_PRESERVES_BLOCK RESTART_VALID_SLEEP_RESETS_BLOCK RESTART_FUTEX_CONSUMES_BLOCK RESTART_SIGRETURN_RESETS_BLOCK"),
    "getcwd": ("raw-differential", "pass", "SIZE_ZERO_ERANGE NULL_BUF_EFAULT SHORT_BUFFER_ERANGE EXACT_FIT_OK"),
    "fcntl": ("raw-differential", "pass", "FOWN_VISIBLE_PID_ROUNDTRIP SETFL_IGNORES_OUTSIDE_MASK SETFL_NONBLOCK_ROUNDTRIP SETFL_APPEND_ROUNDTRIP SETFL_ODIRECT_REGULAR SETFL_NOATIME_OWNER SETFL_NOATIME_DUP_ATIME SETFL_NOATIME_NONOWNER_EPERM SETFL_NOATIME_ANONYMOUS_OWNER FIFO_OPEN_ODIRECT_EINVAL FIFO_OPEN_ODIRECT_WAITS_THEN_EINVAL FIFO_PACKET_BOUNDARY PACKET_WRITE_MERGES_STREAM_TAIL SETFL_ODIRECT_CLEARED_MERGES SETFL_ODIRECT_FIFO SETFL_ODIRECT_PACKETIZES SETFL_ODIRECT_PIPE"),
    "syslog": ("raw-differential", "pass", "NULL_BUF_EINVAL NEGATIVE_LEN_EINVAL ZERO_LEN_NOOP BAD_PTR_EFAULT UNKNOWN_ACTION_EINVAL CONSOLE_LEVEL_EINVAL SIZE_BUFFER_POSITIVE PERMISSION_BEFORE_VALIDATION_EPERM NULL_BUF_EINVAL_ALL_SELECTORS NEGATIVE_LEN_EINVAL_ALL_SELECTORS"),
    "reboot": ("raw-differential", "pass", "MAGIC1_EINVAL MAGIC2_EINVAL RESTART2_NULL_EFAULT RESTART2_BAD_PTR_EFAULT UNKNOWN_CMD_EINVAL CAPABILITY_BEFORE_MAGIC_EPERM"),
    "ioctl": ("raw-differential", "pass", "FIGETBSZ_PSEUDO_EINVAL FIGETBSZ_FILESYSTEM_BLOCK_SIZE PSEUDO_UNSUPPORTED_REFUSALS FSUUID_AND_SYSSFSPATH_ENOTTY FREEZE_AND_THAW_EPERM_UNPRIVILEGED"),
    "mount": ("raw-differential", "pass", "MS_NOUSER_EINVAL SUPERBLOCK_FLAGS_ACCEPTED MAGIC_MASK_STRIPPED"),
    "umount2": ("raw-differential", "pass", "FLAGS_BEFORE_PATH_EINVAL NOFOLLOW_IS_VALID EXPIRE_ROOT_EINVAL EXPIRE_COMBINATION_EINVAL DETACH_NAMESPACE_ROOT_SUCCEEDS VALID_FLAGS_PATH_VERDICT"),
    "pipe2": ("raw-differential", "pass", "UNKNOWN_FLAG_EINVAL NOTIFICATION_ENOPKG FLAG_SPLIT_AND_CLOEXEC PACKET_MODE_ON_WRITE_END_ONLY PACKET_ONE_PAGE_MAX PACKET_SLOT_ACCOUNTING PACKET_WRITE_BOUNDARY SHORT_READ_DISCARDS_PACKET"),
    "syncfs": ("raw-differential", "pass", "PSEUDO_NOOP BAD_FD_EBADF FILESYSTEM_SYNC"),
    "preadv2": ("raw-differential", "pass", "UNKNOWN_FLAG_EOPNOTSUPP APPEND_NOAPPEND_EINVAL HIPRI_ACCEPTED DSYNC_ACCEPTED IOVEC_COPY_BEFORE_FLAGS POS_H_IS_IGNORED POSITION_TRAVELS_IN_POS_L CURRENT_POSITION_FROM_MINUS_ONE"),
    "pwritev2": ("raw-differential", "pass", "UNKNOWN_FLAG_EOPNOTSUPP APPEND_NOAPPEND_EINVAL HIPRI_ACCEPTED DSYNC_ACCEPTED IOVEC_COPY_BEFORE_FLAGS POS_H_IS_IGNORED POSITION_TRAVELS_IN_POS_L CURRENT_POSITION_FROM_MINUS_ONE"),
    "fallocate-mode": ("raw-differential", "pass", "GEOMETRY_BEFORE_MODE_EINVAL UNKNOWN_MODE_EOPNOTSUPP MODE_BEFORE_ACCESS_EOPNOTSUPP PUNCH_REQUIRES_KEEP_SIZE COLLAPSE_REJECTS_KEEP_SIZE UNSHARE_RANGE_EOPNOTSUPP ZERO_RANGE_ACCEPTED"),
    "splice": ("raw-differential", "pass", "FILE_SOURCE_NOT_PACKETIZED PACKET_FLAGS_PRESERVED"),

    "fs-path": ("raw-differential", "pass", "OPEN_CREATE_EXCLUSIVE DIRECTORY_WALK PIPE_PAIR LINK_AND_SYMLINK RENAME_RULES MODE_AND_OWNER MKNOD_TYPES DIRECTORY_NAVIGATION PATHNAME_ONLY_FORMS"),
    "fs-basic": ("raw-differential", "pass", "DESCRIPTOR_IO_AND_SEEK POSITIONED_IO VECTORED_IO_BOUNDS FD_BEFORE_SEEK_AND_VECTOR_ADMISSION SCALAR_USER_RANGE_BEFORE_EOF IOVEC_DESCRIPTOR_FAULT_ORDER IOVEC_RANGE_ADMISSION NATIVE_VECTOR_COUNT_LOW32 PROVIDER_MODE_AND_RANGE_PRECEDENCE ANON_MODE_AND_METHOD_PRECEDENCE DESCRIPTOR_DUPLICATION TRUNCATE_AND_SYNC NON_SEEKABLE_AND_ADVICE_BOUNDS"),
    "fifo-times": ("raw-differential", "pass", "FIFO_DESCRIPTOR_TIMES_SETTABLE FIFO_WRITE_STAMPS_MTIME FIFO_READ_STAMPS_ATIME"),    "tee": ("raw-differential", "pass", "FLAGS_BEFORE_FD_EINVAL ZERO_LEN_BEFORE_FD FD_BEFORE_TYPE_EINVAL SAME_PIPE_EINVAL COPY_RETAINS_SOURCE PACKET_FLAGS_PRESERVED"),
    "vmsplice": ("raw-differential", "pass", "FLAGS_BEFORE_FD_EINVAL BAD_FD_EBADF NON_PIPE_EBADF EMPTY_IOVEC_ZERO GIFT_AND_READBACK READ_IGNORES_PACKET_MODE WRITE_IGNORES_PACKET_MODE"),
    "readahead-types": ("raw-differential", "pass", "OFFSET_AFTER_TYPE_EINVAL NON_REGULAR_EINVAL REGULAR_ACCEPTED"),
    "pidfd-send-signal": ("raw-differential", "pass", "FLAGS_BEFORE_FD_EINVAL MULTIPLE_SCOPE_EINVAL BAD_FD_EBADF SELF_THREAD_PROBE SIGNO_MISMATCH_EINVAL FD_BEFORE_SIGNO PROCESS_GROUP_PROBE_OK PROCESS_GROUP_DELIVERS_SIGUSR1 PROCESS_GROUP_ZOMBIE_LEADER_OK PROCESS_GROUP_REAPED_ESRCH PROCESS_GROUP_ABSENT_ESRCH PROCESS_GROUP_SELF_THREAD_OK"),
})
CONTRACTS.update({
    "socket_creation_order": ("portable-differential", "pass", "FLAG_MASK_EINVAL TYPE_AT_SOCK_MAX_EINVAL TYPE_MASK_MAX_EINVAL FAMILY_BEFORE_TYPE FAMILY_RANGE_EAFNOSUPPORT INET_TYPE_ZERO_ESOCKTNOSUPPORT INET_RDM_ESOCKTNOSUPPORT INET_PROTOCOL_MISS_EPROTONOSUPPORT INET_PROTOCOL_BELOW_MAX_EPROTONOSUPPORT INET_PROTOCOL_RANGE_EINVAL INET_PROTOCOL_FAR_RANGE_EINVAL INET_RAW_PROTOCOL_RANGE_EINVAL INET_RAW_POLICY"),
    "socket_unix_creation": ("portable-differential", "pass", "UNIX_PROTOCOL_EPROTONOSUPPORT UNIX_TYPE_RDM_ESOCKTNOSUPPORT"),
    "socket_netlink_creation": ("portable-differential", "pass", "NETLINK_TYPE_ESOCKTNOSUPPORT NETLINK_TYPE_BEFORE_PROTOCOL NETLINK_PROTOCOL_RANGE_EPROTONOSUPPORT"),
    "socket_netlink_policy": ("portable-differential", "pass", "USERSOCK_PEER_ALLOWED ROUTE_PEER_POLICY REFUSAL_TARGET_BIND REFUSAL_TARGET_CONNECT REFUSAL_SENDER_BIND NETLINK_CONNECT_REFUSES_OTHER_SENDER REFUSAL_PEER_BIND NETLINK_CONNECT_ACCEPTS_PEER NETLINK_CONNECT_PEER_DELIVERED USERSOCK_GROUP_POLICY ROUTE_GROUP_ALLOWED GROUP_NAMED_BIND GROUP_NAMED_ADDRESS_DELIVERED GROUP_NAMED_SINGLE_COPY GROUP_LISTENER_LOOPBACK GROUP_PORT_ZERO_ECONNREFUSED"),
    "socket_address_lengths": ("portable-differential", "pass", "IPV4_BIND_OVERLONG_EINVAL IPV4_BIND_SHORT_EINVAL IPV4_BIND_STORAGE_BOUNDARY IPV6_BIND_RFC2133 IPV6_BIND_SHORT_EINVAL IPV6_BIND_OVERLONG_EINVAL NETLINK_BIND_SHORT_EINVAL NETLINK_BIND_EXACT NETLINK_BIND_LONGER NETLINK_BIND_FAMILY_EINVAL UNIX_BIND_TWO_BYTE_AUTOBINDS UNIX_CONNECT_TWO_BYTE_EINVAL"),
    "socket_sol_socket_table": ("portable-differential", "pass", "GET_SHORT_REPORTS_COPY GET_LINGER_CLAMPED GET_ZERO_LENGTH SET_TYPE_ENOPROTOOPT SET_SNDLOWAT_ENOPROTOOPT SET_PROTOCOL_ENOPROTOOPT SET_SHORT_OPTLEN_EINVAL SET_LINGER_SHORT_EINVAL SET_BAD_LEVEL_ENOPROTOOPT GET_BAD_LEVEL_ENOPROTOOPT SET_NEGATIVE_OPTLEN_EINVAL NEGATIVE_SNDBUF_CLAMPS NEGATIVE_SNDBUF_READS_MAX NEGATIVE_RCVBUF_CLAMPS NEGATIVE_RCVBUF_READS_MAX INET_NEGATIVE_SNDBUF_CLAMPS INET_NEGATIVE_SNDBUF_READS_MAX INET_NEGATIVE_RCVBUF_CLAMPS INET_NEGATIVE_RCVBUF_READS_MAX RCVTIMEO_FRESH_ZERO SNDTIMEO_FRESH_ZERO RCVTIMEO_JIFFY_ROUND_TRIP SNDTIMEO_ROUND_TRIP RCVTIMEO_INVALID_USEC_EDOM RCVTIMEO_NEGATIVE_SECONDS_ZERO RCVTIMEO_SHORT_LEN_EINVAL BSDCOMPAT_READS_ZERO PEEK_OFF_SET_EOPNOTSUPP PEEK_OFF_GET_EOPNOTSUPP RCVBUFFORCE_UNCLAMPED SNDBUFFORCE_UNCLAMPED SNDBUF_DEFAULT_ADMITS_212960 SNDBUF_DEFAULT_REFUSES_212961 SNDBUF_RAISED_ADMITS_400000 SNDBUF_FLOOR_4608 SNDBUF_FLOOR_ADMITS_4576 SNDBUF_FLOOR_REFUSES_4577 RCVBUF_FIRST_DATAGRAM_ADMITTED RCVBUF_SECOND_DATAGRAM_EAGAIN GET_NEGATIVE_OPTLEN_EINVAL GET_UNREADABLE_OPTLEN_EFAULT GET_UNKNOWN_LEVEL_NEGATIVE_OPTLEN_EOPNOTSUPP GET_UNKNOWN_LEVEL_UNREADABLE_OPTLEN_EOPNOTSUPP GET_UNKNOWN_LEVEL_EOPNOTSUPP BINDTODEVICE_NETLINK_FRESH_UNBOUND BINDTODEVICE_NETLINK_ROUND_TRIP BINDTODEVICE_NETLINK_SHORT_BUFFER_EINVAL BINDTODEVICE_NETLINK_LONG_REQUEST_TRUNCATES BINDTODEVICE_NETLINK_UNKNOWN_NAME_ENODEV BINDTODEVICE_NETLINK_UNREADABLE_NAME_EFAULT BINDTODEVICE_NETLINK_EMPTY_UNBINDS BINDTODEVICE_NETLINK_REBIND_ALLOWED BINDTODEVICE_UNIX_ROUND_TRIP BINDTODEVICE_PACKET_ROUND_TRIP UNPRIVILEGED_RCVBUFFORCE_EPERM UNPRIVILEGED_BINDTODEVICE_FIRST_SET UNPRIVILEGED_BINDTODEVICE_REBIND_EPERM"),
    "socket_netlink_option_table": ("portable-differential", "pass", "ADD_ABOVE_NGROUPS_EINVAL ADD_ZERO_EINVAL LISTEN_ALL_NSID_POLICY SET_UNKNOWN_ENOPROTOOPT GET_UNKNOWN_ENOPROTOOPT"),
    "socket_null_operations": ("portable-differential", "pass", "NETLINK_LISTEN_EOPNOTSUPP NETLINK_ACCEPT_EOPNOTSUPP NETLINK_ACCEPT4_EOPNOTSUPP NETLINK_SHUTDOWN_EOPNOTSUPP NETLINK_SHUTDOWN_INVALID_HOW_EOPNOTSUPP NETLINK_SOCKETPAIR_EOPNOTSUPP INET_SOCKETPAIR_EOPNOTSUPP INET_SOCKETPAIR_PROTOCOL_EPROTONOSUPPORT INET_SOCKETPAIR_TYPE_ESOCKTNOSUPPORT SOCKETPAIR_FLAG_MASK_EINVAL ACCEPT4_BADFD_BADFLAG SOCKETPAIR_RESERVES_FDS"),
})
CONTRACTS.update({
    "lsm-self-attr": ("raw-differential", "pass", "LIST_MODULES_ARGUMENTS GET_SELF_ATTR_ARGUMENT_ORDER GET_SELF_ATTR_UNOWNED_ID_EOPNOTSUPP SET_SELF_ATTR_STRUCTURE SET_SELF_ATTR_UNOWNED_ID_EOPNOTSUPP"),
})
CONTRACTS.update({
    "gettimeofday": ("raw-differential", "pass", "READ_BRACKETS_CLOCK_REALTIME NULL_ARGUMENTS_ACCEPTED TIMEZONE_ONE_SHOT_SPENT_BY_TV_STORE TIMEZONE_ROUND_TRIP MONOTONIC_RAW_SHARES_MONOTONIC_OFFSET TIMEZONE_EFAULT"),
    "settimeofday": ("raw-differential", "pass", "SUBSECOND_EINVAL_BEFORE_TIMEZONE TIMEZONE_EFAULT_BEFORE_SECONDS SUBSECOND_EINVAL_BEFORE_SECONDS TIMEZONE_RANGE_EINVAL_PRESERVES SET_TO_TIME_BOUND_EINVAL BEFORE_MONOTONIC_EINVAL"),
    "settimeofday-unprivileged": ("raw-differential", "pass", "BOUND_BEFORE_CAPABILITY CAPABILITY_BEFORE_TIMEZONE_RANGE ALARM_FLAGS_BEFORE_CAPABILITY"),
    "clock_settime": ("raw-differential", "pass", "CLOCK_CLASSIFICATION_EINVAL COPY_IN_EFAULT CPU_CLOCK_EPERM_AFTER_COPY CPU_SETTER_IGNORES_TIME_FIELDS SET_TO_TIME_BOUND_EINVAL BEFORE_MONOTONIC_EINVAL"),
    "clock_getres": ("raw-differential", "pass", "SCHEDULER_CLOCKS_ARE_NANOSECOND ACCOUNTING_CLOCKS_EXCEED_NANOSECOND NULL_AND_UNKNOWN_IDS PID_RESOLUTION_BEFORE_RESOLUTION_VALUE"),
    "clock_nanosleep": ("raw-differential", "pass", "UNSUPPORTED_CLOCKS_EOPNOTSUPP_BEFORE_COPY UNKNOWN_CLOCK_EINVAL SUPPORTED_CLOCK_COPY_BEFORE_VALIDATION UNKNOWN_FLAGS_IGNORED ALARM_OUTCOME_MATCHES_CONFIG ENCODED_SELF_THREAD_IS_EINVAL PROCESS_CPUTIME_ZERO_INTERVAL"),
    "adjtimex": ("raw-differential", "pass", "BARE_READ_INITIAL_STATE UNKNOWN_MODE_BITS_ECHOED ADJ_ADJTIME_REQUIRES_SINGLESHOT SINGLESHOT_RETURNS_PREVIOUS SS_READ_REPORTS_RESIDUAL STATUS_READONLY_BITS_DROPPED NANO_RESOLUTION_RENDER OFFSET_TRUNCATION_BOUNDED_BY_ONE_NANOSECOND MICRO_RESOLUTION_CLAMPS MICRO_WINS_OVER_NANO TAI_OFFSET_READBACK SETOFFSET_DISCONTINUITY SETOFFSET_VALIDATION"),
    "clock_adjtime": ("raw-differential", "pass", "REALTIME_SHARES_ADJTIMEX_CORE CLOCKS_WITHOUT_CLOCK_ADJ_ARE_EOPNOTSUPP UNKNOWN_CLOCK_IS_EINVAL COPY_IN_PRECEDES_CLASSIFICATION"),
    "identity-ids": ("raw-differential", "pass", "PLAIN_GETTER_AGREEMENT DISTINCT_ID_FIELDS RESID_FAULT_PREFIX_ORDER"),
    "identity-switch": ("raw-differential", "pass", "SETUID_CAPABILITY_BRANCH SETUID_SAVED_ID_ADMISSION SETGID_CAPABILITY_BRANCH CREDENTIAL_CHANGES_STAY_IN_CHILD"),
    "identity-groups": ("raw-differential", "pass", "GETGROUPS_LENGTH_PROTOCOL SETGROUPS_SORT_AND_STATE SETGROUPS_ADMISSION_BEFORE_VALIDATION GROUP_LIST_CHANGES_STAY_IN_CHILD"),
    "identity-fsids": ("raw-differential", "pass", "SETFSUID_RETURNS_PRIOR_AND_OWNS_FILE SETFSGID_RETURNS_PRIOR_AND_OWNS_FILE UNPRIVILEGED_FSID_REQUEST_IS_A_QUERY FSUID_PUBLICATION_UPDATES_FILESYSTEM_CAPS"),
    "identity-limits": ("raw-differential", "pass", "GETRLIMIT_SNAPSHOT_AND_ERRORS SETRLIMIT_AND_PRLIMIT64_VALIDATION_ORDER LIMIT_MUTATION_AND_CAPABILITY_BRANCH PRLIMIT64_CROSS_PROCESS_ADMISSION LIMIT_CHANGES_STAY_IN_CHILD"),
    "identity-usage": ("raw-differential", "pass", "SELECTOR_VALIDATION_ORDER SELF_AND_THREAD_ACCOUNTING CHILDREN_LEDGER_EXCLUDES_SELF CHILDREN_LEDGER_AFTER_WAIT"),
    "identity-personality": ("raw-differential", "pass", "QUERY_AND_REPLACE_RETURNS_PRIOR UNAME_OVERRIDES_FOLLOW_PERSONALITY"),
    "identity-uts": ("raw-differential", "pass", "HOSTNAME_ERROR_ORDER DOMAINNAME_ERROR_ORDER PRIVATE_UTS_MUTATION GLOBAL_UTS_NAMES_UNCHANGED"),
    "time-timer": ("raw-differential", "pass", "NANOSLEEP_REQUEST_RANGE ITIMER_WHICH_EINVAL ALARM_ARM_AND_REMAINDER TIMES_NULL_ACCEPTED TIMER_ARM_READ_BACK_AND_DELETE TIMER_UNKNOWN_FLAGS_IGNORED_DISARM_CLEARS_INTERVAL SIGEV_NONE_DISARM_REPORTS_STALE_EXPIRY TIMERFD_ARM_READ_BACK"),
    "timerfd-alarm": ("raw-differential", "pass", "INHERITED_ALARM_RECHECKS_CAPABILITY INPUT_ERRORS_PRECEDE_CAPABILITY DENIAL_PRESERVES_DISARMED_STATE ORDINARY_INHERITED_TIMER_REMAINS_USABLE"),
    "timer_create": ("raw-differential", "pass", "ALARM_COPYOUT_BEFORE_ADMISSION CLOCK_CLASSIFICATION_ERRNOS SIGEV_THREAD_ACCEPTED ALARM_CLOCK_OUTCOME_DOCUMENTED"),
    "timer_getoverrun": ("raw-differential", "pass", "ZERO_BEFORE_FIRST_SIGNAL INVALID_ID_EINVAL SIGEV_NONE_NEVER_LATCHES_OVERRUN"),
    "wait4": ("raw-differential", "pass", "wait4-int-min-esrch wait4-unknown-option wait4-wnowait-unknown wait4-wnohang-flags-zero wait4-wclone-excludes-sigchld wait4-wuntraced-reports-stop wait4-stop-consumed-once wait4-wcontinued-reports-continue wait4-continue-consumed-once wait4-wnohang-zero wait4-reaped-child-echild wait4-wnothread-thread-create wait4-wnothread-sibling-echild wait4-wnothread-any-live-zero wait4-wnothread-own-live-zero wait4-wnothread-zombie-sibling-echild wait4-wnothread-zombie-group-reap wait4-wnothread-thread-join outer-subreaper-enable outer-subreaper-release-pipe outer-subreaper-identity-pipe outer-subreaper-runtime-fork outer-subreaper-container-identity outer-subreaper-runtime-reap outer-subreaper-container-live outer-subreaper-container-release outer-subreaper-real-container-status outer-subreaper-container-reaped outer-subreaper-disable"),
    "waitid": ("raw-differential", "pass", "waitid-unknown-option waitid-no-event-bit waitid-nowait-alone waitid-p-pid-zero waitid-p-pid-negative waitid-p-pgid-negative waitid-p-pidfd-negative waitid-bad-idtype waitid-p-all-ignores-upid waitid-echild-zeroes-info waitid-rusage-fault-before-info waitid-wnohang-zeroes-info waitid-nowait-preserves-stop waitid-consume-after-nowait waitid-consumed-once waitid-exited-status waitid-reaped-child-echild"),
    "sched_rr_get_interval": ("raw-differential", "pass", "rr-negative-pid rr-self-succeeds rr-fifo-is-infinity rr-null-interval"),
    "sched_attr": ("raw-differential", "pass", "setattr-size-zero-means-ver0 setattr-size-47-e2big setattr-size-4097-e2big setattr-err-size-writes-back setattr-negative-pid setattr-nonzero-flags setattr-null-attr setattr-reclaim-on-other setattr-overrun-on-other setattr-restore setattr-unknown-flag getattr-size-47-einval getattr-size-0-einval getattr-size-4097-einval getattr-size-page-accepted getattr-page-clears-tail getattr-size-4097-einval getattr-null-attr getattr-negative-pid getattr-unknown-flags getattr-dl-dynamic-on-other getattr-unknown-flag-bad-pid-esrch getattr-ver0-fields"),
    "mempolicy": ("raw-differential", "pass", "mbind-unaligned-start mbind-unknown-flag mbind-bad-mode-before-mask set_mempolicy-bad-mode set_mempolicy-balancing-default set_mempolicy-balancing-preferred set_mempolicy-balancing-interleave set_mempolicy-static-and-relative set_mempolicy-balancing-bind-reads-mask set_mempolicy-balancing-preferred-many-reads-mask set_mempolicy-static-bind-reads-mask set_mempolicy-relative-bind-reads-mask set_mempolicy-maxnode-too-long set_mempolicy-maxnode-at-bound-faults set_mempolicy-mask-ptr-fault set_mempolicy-bind-mask-ptr-fault set_mempolicy-prefered-mask-ptr-fault set_mempolicy-default-accepts-empty-mask set_mempolicy-default-accepts-absent-mask set_mempolicy-default-rejects-nonempty-mask set_mempolicy-bind-rejects-empty-mask set_mempolicy-bind-rejects-absent-mask set_mempolicy-preferred-empty-is-local set_mempolicy-restore-default set_mempolicy-preferred-disallowed-mask mbind-zero-length-skips-mask-validation mbind-move-all-unprivileged-eperm get_mempolicy-mems-allowed-skips-addr get_mempolicy-addr-without-flag get_mempolicy-unknown-flags get_mempolicy-f-node-without-addr get_mempolicy-tiny-maxnode get_mempolicy-mems-allowed-tiny-maxnode get_mempolicy-mems-allowed-zero-policy get_mempolicy-mems-allowed-policy-fault get_mempolicy-f-node-addr-writes-mask set_mempolicy-static-bind-keeps-user-mask get_mempolicy-reports-mode-and-user-mask set_mempolicy-restore-default-after-static set_mempolicy-mask-bit-above-max-numnodes mbind-default-spans-middle-hole mbind-default-strict-spans-middle-hole mbind-local-rejects-middle-hole mbind-bind-rejects-middle-hole mbind-default-whole-range-hole mbind-default-spans-head-hole set_mempolicy-checks-high-word-first set_mempolicy-default-drops-mode-flags get_mempolicy-default-keeps-no-mode-flags get_mempolicy-f-node-addr-unpopulated get_mempolicy-f-node-addr-prot-none get_mempolicy-f-node-addr-hole get_mempolicy-f-addr-prot-none-reports-vma-policy get_mempolicy-f-node-interleave-task-policy get_mempolicy-f-node-weighted-interleave-task-policy get_mempolicy-f-node-preferred-many-einval get_mempolicy-clears-window-past-node-mask get_mempolicy-window-too-long-keeps-policy"),
    "open-tree": ("raw-differential", "pass", "CLONE_CLOEXEC_IDENTITY FLAG_BITS_BEFORE_PATH RECURSIVE_REQUIRES_CLONE"),
    "fsconfig": ("raw-differential", "pass", "SHAPE_AND_COPY_ORDER UNKNOWN_COMMAND_EOPNOTSUPP CONTEXT_FD_EINVAL"),
    "fsmount": ("raw-differential", "pass", "SCALARS_BEFORE_DESCRIPTOR UNCREATED_CONTEXT_EINVAL TMPFS_CLONE_CLOEXEC"),
    "fspick": ("raw-differential", "pass", "FLAGS_BEFORE_PATH MOUNT_ROOT_ONLY CLOEXEC_CONTEXT_FD"),
    "statmount": ("raw-differential", "pass", "FLAGS_BEFORE_REQUEST BY_FD_REQUEST_EXCLUSIVE BY_FD_EBADF STRING_REQ_EOVERFLOW BY_FD_PREFIX_MASK"),
    "quotactl": ("raw-differential", "pass", "TYPE_BEFORE_PATH BLOCK_DEVICE_REQUIRED NULL_SPECIAL_ERRNO SYNC_ALL_WITHOUT_SPECIAL QUOTA_TYPE_ACTIVATION QUOTA_LIMIT_UNITS QUOTA_NEXT_ID_INCLUSIVE QUOTA_ID_ZERO_INFO_ROUTING QUOTA_UNHANDLED_SELECTORS_EINVAL QUOTA_OVER_MAXIMUM_ERANGE QUOTA_TYPE_DEACTIVATION"),
    "quotactl-fd": ("raw-differential", "pass", "FD_BEFORE_TYPE NON_PATH_FD_ENOSYS QUOTAON_DEFERRED_EINVAL PROVIDER_STATE_ERRNO"),
    "pivot-root": ("raw-differential", "pass", "PATH_BEFORE_CAPABILITY LOOKUP_DIRECTORY_NEW_ROOT LOOKUP_DIRECTORY_PUT_OLD DETACHED_OLD_CWD_REPEATED_UMOUNT_EINVAL"),
    "fanotify-init": ("raw-differential", "pass", "UNKNOWN_FLAG_EINVAL CLASS_CONFLICT_EINVAL ACCESS_MODE_EINVAL GROUP_FD_CLOEXEC"),
    "fanotify-mark": ("raw-differential", "pass", "SCALARS_BEFORE_DESCRIPTOR DESCRIPTOR_BEFORE_PATH EMPTY_AND_OVERFLOW_MASK SCOPE_RULES_BEFORE_PATH ONLYDIR_TARGET_TYPE FLUSH_IGNORES_PATH"),
    "keyring-random": ("portable-differential", "pass", "GETRANDOM_VALIDATION GETRANDOM_INSECURE_DELIVERY ADD_KEY_VALIDATION REQUEST_KEY_CALLOUT KEYCTL_READ_RULES KEYCTL_VALIDATION"),
    "landlock-create": ("raw-differential", "pass", "ABI_VERSION_10 QUERY_ARGUMENT_ORDER RULESET_SIZE_ORDER ZERO_FILLED_EXTENSION EMPTY_HANDLED_ENOMSG ABI10_HANDLED_MASKS QUIET_MASK_SUBSET"),
    "landlock-add-rule": ("raw-differential", "pass", "RULE_FLAG_VALIDATION EMPTY_ACCESS_ENOMSG UNHANDLED_AND_QUIET_REJECTS DESCRIPTOR_ERROR_ORDER NON_DIRECTORY_ACCESS_FILE RESOLVE_UNIX_RULE_ACCEPTED NET_PORT_UDP_RIGHTS QUIET_RULE_ACCEPTED RULESET_ISOLATION"),
    "landlock-restrict-self": ("raw-differential", "pass", "NO_RULESET_MATRIX RULESET_DESCRIPTOR_ERRORS TSYNC_SYNCHRONIZES_SIBLINGS TSYNC_PROPAGATES_NO_NEW_PRIVS NO_TSYNC_LEAVES_SIBLING"),
    "landlock-unix-resolve": ("raw-differential", "pass", "OUTSIDE_DOMAIN_EACCES ALLOW_RULE_PERMITS SAME_DOMAIN_PERMITS"),
    "landlock-net-port": ("raw-differential", "pass", "BIND_UDP_PORT_RULES BIND_PORT_ZERO_IS_A_RULE_TARGET UDP_AUTOBIND_REQUIRES_PORT_ZERO CONNECT_SEND_UDP_PORT_RULES"),
})
CONTRACTS.update({
    "futex-abi-opcode": ("portable-differential", "pass", "WAKE_REALTIME LOCK_PI_REALTIME WAIT_BITSET_REALTIME LOCK_PI2_REALTIME WAKE_HIGH_BIT WAKE_BIT11 WAIT_ROBUST_UNLOCK LOCK_PI_ROBUST_UNLOCK FD MISALIGNED WAKE_BITSET_ZERO WAKE_ZERO_NO_WAITERS"),
    "futex-abi-wake-zero": ("portable-differential", "pass", "WAKE_ZERO_LIMIT"),
    "futex-abi-requeue": ("portable-differential", "pass", "WOKEN REQUEUED DRAINED EAGAIN"),
    "futex-abi-pi-word": ("portable-differential", "pass", "LOCKED UNLOCK_RC_ZERO UNLOCK_WORD_ZERO EPERM TRYLOCK ESRCH_BAD_OWNER WAITERS_BAD_OWNER"),
    "futex-abi-pi-timeout": ("portable-differential", "pass", "ETIMEDOUT LOCKPI2 NEGATIVE_TS_EINVAL"),
    "futex-abi-requeue-pi": ("portable-differential", "pass", "REQUEUED WAITER_RC TARGET_WORD UNLOCKED EINVAL_SELF EINVAL_WAKE2 VAL3_ZERO_EAGAIN EINVAL_ALIAS EAGAIN_ALIAS EINVAL_CMP_ALIAS"),
    "futex-abi-futex2-flags": ("portable-differential", "pass", "NUMA_OK NUMA_EINVAL MPOL_OK RESERVED_EINVAL SIZE_EINVAL ALIGN_EINVAL MASK0_EINVAL"),
})
CONTRACTS.update({
    "sysadmin-abi.ptrace-requests": ("raw-differential", "pass", "PTRACE_SETOPTIONS_UNKNOWN_BITS_EINVAL PTRACE_OLDSETOPTIONS_ACCEPTED PTRACE_SETOPTIONS_EXITKILL_ACCEPTED PTRACE_EXITKILL_ACCEPTED PTRACE_SUSPEND_SECCOMP_ADMITTED PTRACE_SEIZE_SUSPEND_SECCOMP_GATE PTRACE_UNKNOWN_REQUEST_EIO PTRACE_RESUME_BAD_SIGNAL_EIO PTRACE_GETREGSET_UNKNOWN_TYPE_EINVAL PTRACE_GET_SYSCALL_INFO_SIZE PTRACE_GET_SYSCALL_INFO_OP PTRACE_GET_SYSCALL_INFO_ARCH PTRACE_GET_SYSCALL_INFO_RESERVED PTRACE_GET_SYSCALL_INFO_FLAGS PTRACE_GET_SYSCALL_INFO_SHORT_BUFFER_SIZE PTRACE_GET_SYSCALL_INFO_SHORT_BUFFER_OP PTRACE_DETACH_ACCEPTED PTRACE_TRACEE_EXIT_STATUS"),
    "sysadmin-abi.unshare-flags": ("raw-differential", "pass", "UNSHARE_ZERO_NOOP UNSHARE_THREAD_NOOP UNSHARE_SIGHAND_NOOP UNSHARE_VM_NOOP UNSHARE_THREAD_FS_NOOP UNSHARE_FILES_OK UNSHARE_PIDFD_EINVAL UNSHARE_SETTLS_EINVAL UNSHARE_IO_EINVAL UNSHARE_CLEAR_SIGHAND_EINVAL UNSHARE_EMPTY_MNTNS_ACCEPTED UNSHARE_EMPTY_MNTNS_ROOT_IS_NAMESPACE_ROOT UNSHARE_EMPTY_MNTNS_DROPS_SUBMOUNTS"),
    "sysadmin-abi.swap-flags": ("raw-differential", "pass", "SWAPON_BAD_FLAGS_EINVAL SWAPON_BAD_FLAGS_ABSENT_PATH_EINVAL SWAPON_EMPTY_PATH_ENOENT SWAPOFF_EMPTY_PATH_ENOENT"),
    "sysadmin-abi.module-image": ("raw-differential", "pass", "INIT_MODULE_ZERO_LEN_ENOEXEC INIT_MODULE_SHORT_IMAGE_ENOEXEC INIT_MODULE_HEADER_SIZE_NULL_EFAULT INIT_MODULE_BAD_IMAGE_PRECEDES_BAD_PARAMS DELETE_MODULE_EMPTY_NAME_ENOENT DELETE_MODULE_UNKNOWN_NAME_ENOENT DELETE_MODULE_STRAY_FLAGS_STILL_ENOENT"),
    "sysadmin-abi.kexec-load": ("raw-differential", "pass", "KEXEC_RESERVED_FLAG_BIT_EINVAL KEXEC_UNKNOWN_ARCH_EINVAL KEXEC_SEGMENT_COUNT_OVER_MAX_EINVAL KEXEC_UNALIGNED_DESTINATION_EADDRNOTAVAIL KEXEC_DESTINATION_ABOVE_LIMIT_EADDRNOTAVAIL KEXEC_BUFSZ_OVER_MEMSZ_EINVAL KEXEC_ADDRESS_ERROR_PRECEDES_BUFSZ_ERROR KEXEC_OVERLAPPING_DESTINATIONS_EINVAL KEXEC_ZERO_LENGTH_DESTINATION_ACCEPTED KEXEC_UNLOAD_AFTER_ZERO_LENGTH_ACCEPTED"),
    "memfd-create": ("portable-differential", "pass", "MFD_FLAG_VALIDATION MFD_NAME_RULES MFD_CLOEXEC_STATE MFD_INODE_MODE MFD_SEAL_ADMISSION MFD_FILE_SHAPE MFD_ANONYMOUS_SEALED_EXEC MFD_EXEC_OBJECT_IDENTITY MFD_CREATOR_FS_IDS MFD_PROC_REOPEN_OFD MFD_PROC_REOPEN_DAC UNLINKED_PROC_REOPEN_IDENTITY"),
    "identity-pgid": ("raw-differential", "pass", "GETPGRP_AND_GETPGID_AGREE GETPGID_ERRORS GETSID_SELF_AND_ERRORS SETSID_MAKES_A_NEW_SESSION_AND_REFUSES_TWICE"),
    "identity-setres": ("raw-differential", "pass", "SETRESUID_NOOP_AND_FSUID_FOLLOWS_EUID_APPLIED SETRESUID_FULL_TRIPLE_AND_CAPABILITY_BRANCH SETRESGID_FULL_TRIPLE_AND_CAPABILITY_BRANCH SETREUID_SAVED_ID_FOLLOWS_EFFECTIVE SETREGID_SAVED_ID_FOLLOWS_EFFECTIVE"),
    "identity-capget": ("raw-differential", "pass", "EFFECTIVE_SET_MATCHES_GETPID_CAPS VERSION_VALIDATION_WRITES_PREFERRED_VERSION PID_SELECTOR_AND_ERRORS VERSION_ONLY_HEADER_BOUNDARY"),
    "futex-abi-requeue-pi-owned": ("portable-differential", "pass", "OWNED_RC OWNED_WORD WAITER_BLOCKED HANDOFF_WORD WAITER_RC UNLOCKED"),
    "futex-abi-requeue-pi-held": ("portable-differential", "pass", "HELD_RC HELD_WORD WAITER_BLOCKED HANDOFF_WORD WAITER_RC UNLOCKED"),
    "futex-abi-requeue-pi-plain": ("portable-differential", "pass", "PLAIN_SOURCE_EINVAL TARGET_UNTOUCHED WAKE_RC WAITER_RC"),
    "sysvipc-limits": ("namespace-isolation", "pass", "CEILING_DEFAULTS_MATCH_UAPI CEILINGS_ARE_IPC_NAMESPACE_LOCAL ZERO_CEILING_REFUSES_CREATION CEILING_WRITE_RANGE_ERRORS WRAPPED_SIZE_IS_ENOSPC"),
    "sysvipc-semget-bounds": ("nsems-before-key", "pass", "OVERSIZE_NSEMS_EINVAL_BEFORE_KEY_LOOKUP ZERO_NSEMS_ACCEPTED_FOR_LIVE_KEY ZERO_NSEMS_EINVAL_FOR_NEW_SET"),
    "sysvipc-task-pid": ("nested-pid-namespace", "pass", "MSG_LSPID_RENDERS_PID_VNR MSG_LRPID_RENDERS_PID_VNR SEM_GETPID_RENDERS_PID_VNR"),
    "sysvipc-shmat-range": ("address-limit", "pass", "MISALIGNED_ADDRESS_EINVAL ALIGNED_ADDRESS_ABOVE_TASK_SIZE_ENOMEM"),
    "sysvipc-ids": ("reuse-progression", "pass", "IDENTIFIER_NEVER_REUSED_IMMEDIATELY RETIRED_IDENTIFIER_STAYS_INVALID NO_IDENTIFIER_REPEAT_WITHIN_CYCLE"),
    "sysvipc-stat": ("index-resolution", "pass", "STAT_RETURNS_FULL_IDENTIFIER STAT_MASKS_INDEX_BITS IPC_STAT_RETURNS_ZERO"),
    "sysvipc-info": ("max-index", "pass", "INFO_AND_FAMILY_INFO_AGREE MAX_INDEX_COVERS_LIVE_OBJECT"),
    "sysvipc-sem": ("flags", "pass", "UNKNOWN_FLAG_BITS_IGNORED WAIT_ZERO_WITH_UNDO_SUCCEEDS WAIT_ZERO_WITH_UNDO_EAGAIN"),
    "sysvipc-sem-undo": ("undo-range", "pass", "UNDO_RANGE_REPORTS_ERANGE ERANGE_LEAVES_VALUE_UNCHANGED"),
    "sysvipc-sem-undo-unshare": ("unshare-detaches", "pass", "UNSHARE_APPLIES_UNDO_ONCE"),
    "sysvipc-control": ("ipc64", "pass", "IPC64_COMMAND_EINVAL PLAIN_COMMAND_STILL_WORKS"),
    "sysvipc-shm-lock": ("lock-memlock", "pass", "SHM_LOCK_ZERO_MEMLOCK_EPERM"),
    "sysvipc-shm-hugetlb": ("hugetlb-existing-key", "pass", "EXISTING_KEY_IGNORES_HUGETLB"),
    "sysvipc-shm-dest": ("dest-stat", "pass", "DEST_SEGMENT_STILL_STATABLE DEST_SEGMENT_RETURNS_FULL_ID DESTROYED_SEGMENT_EINVAL"),
    "sysvipc-errno": ("order", "pass", "SEMOP_EFBIG_BEFORE_EACCES MSGSND_FAULTS_BEFORE_VALIDATION MSGSND_SIZE_AND_TYPE_BEFORE_ID TABLE_COMMANDS_REJECT_NEGATIVE_ID SEMCTL_VALUE_AND_SEMNUM_ORDER SEMTIMEDOP_COUNT_AND_TIMEOUT_ORDER MSGRCV_NEGATIVE_SIZE_EINVAL IPC_SET_COPY_BEFORE_IDENTIFIER SEMOP_VECTOR_COPY_BEFORE_VALIDATION"),
    "sysvipc-owner": ("set", "pass", "OWNER_HANDS_OBJECT_TO_UNHELD_ID"),
    "sysvipc-record": ("layout", "pass", "MSQID_DS_LAYOUT_MATCHES_LINUX SEMID_DS_LAYOUT_MATCHES_LINUX SHMID_DS_LAYOUT_MATCHES_LINUX"),
    "sysvipc-msg": ("exclusive-create-order", "pass", "EXCLUSIVE_CREATE_BEFORE_PERMISSION"),
    "mq_open": ("raw-differential", "pass", "DEFAULT_ATTRIBUTES HARD_LIMIT_CAPABILITY RLIMIT_CHARGE_BOUNDARY OPEN_EXISTING_PRECEDENCE CREATE_ACCMODE_THREE NAME_SYNTAX NAME_LENGTH_BOUNDARY OPEN_FD_LIFETIME FD_CLOEXEC_UNCONDITIONAL"),
    "mq_unlink": ("raw-differential", "pass", "UNLINK_NAME_SYNTAX STICKY_DIRECTORY_EPERM OWNER_AND_REUSE OWNER_AUTHORITY"),
    "mq_timedsend": ("raw-differential", "pass", "ARGUMENT_PRECEDENCE FULL_QUEUE_EAGAIN PRIORITY_ORDER BLOCKED_SENDER_HANDOFF"),
    "mq_timedreceive": ("raw-differential", "pass", "EMSGSIZE_BEFORE_EAGAIN PRIORITY_ORDER DEQUEUE_BEFORE_COPYOUT"),
    "mq_notify": ("raw-differential", "pass", "ONE_SHOT_EMPTY_EDGE EMPTY_EDGE_REARM ARGUMENT_VALIDATION PIPELINED_RECEIVE_SKIPS_NOTIFY DESCRIPTOR_FLUSH_DISARMS"),
    "mq_getsetattr": ("raw-differential", "pass", "INPUT_FLAGS_FD_ORDER ATTRIBUTES_AND_PADDING COMMIT_BEFORE_COPYOUT_OFD_SCOPE PREVIOUS_FLAGS_AND_TEARDOWN"),
})
CONTRACTS.update({
    "socket_msg.sendmmsg_flags": ("raw-differential", "pass", "SENDMMSG_TWO SENDMMSG_TWO_RECORDS SENDMMSG_EOR SENDMMSG_EOR_RECORD SENDMMSG_UNDEFINED_FLAG SENDMMSG_UNDEFINED_RECORD SENDMMSG_HEADER_FLAGS_IGNORED SENDMMSG_MORE_CORKS SENDMMSG_MORE_PENDING SENDMMSG_MORE_FLUSH SENDMMSG_MORE_MERGED OOB_SENDMMSG_STREAM_BYTES"),
    "socket_msg.peek_waitall_tcp": ("raw-differential", "pass", "TCP_PEEK_LISTENER TCP_PEEK_HELPER TCP_PEEK_CONNECT TCP_PEEK_TEN TCP_PEEK_LEAVES_QUEUE TCP_PEEK_JOIN TCP_PEEK_DONE"),
    "socket_name_record": ("portable-differential", "pass", "GETSOCKNAME_UNBOUND_ZERO NAME_BIND GETSOCKNAME_BOUND_PORT GETPEERNAME_UNCONNECTED_ENOTCONN GETSOCKNAME_BADLEN_EFAULT GETSOCKNAME_LENGTH_BEFORE_FAULT RECVFROM_NAME_SOCKET RECVFROM_LENGTH_BEFORE_FAULT AUTOBIND_NAME_BIND UNIX_AUTOBIND_NAME_RECORD RECVFROM_CONNECTED_STREAM_NAME_ABSENT RECVMSG_CONNECTED_STREAM_NAME_ABSENT RECVFROM_CONNECTED_STREAM_NEGATIVE_LENGTH_EINVAL RECVFROM_DATAGRAM_NAME_PRESENT"),
    "futex-abi-waitv-numa": ("portable-differential", "pass", "PROBE_EINVAL NO_NODE_WRITEBACK ALIGN_EINVAL BAD_NODE_EINVAL RO_NODE_EFAULT"),
    "futex-abi-requeue-pi-signal": ("portable-differential", "pass", "REQUEUED_WAITER_EWOULDBLOCK"),
    "futex-abi-pi-signal": ("portable-differential", "pass", "LOCK_PI_SA_RESTART_RESUMES"),
    "sched_query": ("raw-differential", "pass", "sched-getscheduler-negative-pid sched-getscheduler-unknown-pid sched-getparam-negative-pid sched-getparam-null-param sched-getparam-unknown-pid sched-getscheduler-self sched-getparam-self sched-query-child-batch sched-query-zombie-waitid sched-getscheduler-zombie-keeps-policy sched-getparam-zombie-reports-zero sched-getscheduler-after-reap sched-getparam-after-reap sched-getscheduler-exiting-keeps-policy"),
    "getpriority": ("raw-differential", "pass", "BAD_SELECTOR MISSING_PID MISSING_PGRP UNMAPPED_UID UID_FIXTURE_EMPTY SELECTOR_FIXTURE_EXIT PROCESS_RAW_RETURN GROUP_BEST_NICE REAL_UID_BEST_NICE EFFECTIVE_UID_NOT_SELECTED NATIVE_INT_TRUNCATION REAPED_PID"),
    "exit_group": ("raw-differential", "pass", "LEADER_EXIT_GROUP_TEARDOWN NONLEADER_EXIT_GROUP_TEARDOWN"),
    "setpriority": ("raw-differential", "pass", "setpriority-limited-child-ready setpriority-target-rlimit-nice-eacces setpriority-cap-sys-nice-lowers setpriority-zombie-exited setpriority-zombie-target-rlimit-nice getpriority-zombie-lowered-nice setpriority-zombie-above-target-rlimit-eacces"),
    "ioprio": ("raw-differential", "pass", "ioprio-set-none-with-level ioprio-set-invalid-class ioprio-set-bad-which ioprio-get-bad-which ioprio-set-self ioprio-get-self-roundtrip ioprio-set-self-none ioprio-get-self-reports-stored-none ioprio-get-pgrp-derives-from-nice ioprio-get-pgrp-best-of-group ioprio-zombie-reports-default ioprio-zombie-set-is-a-noop ioprio-zombie-keeps-default ioprio-get-after-reap ioprio-set-after-reap"),
    "ptrace_stop": ("raw-differential", "pass", "wait4-traceme-stop-without-wuntraced waitid-traceme-stop-is-cld-trapped ptrace-tracee-resumes-and-reaps-after-detach"),
    "aio": ("portable-differential", "pass", "IO_SETUP_VALIDATION IO_SUBMIT_OPCODE_VALIDATION IO_CANCEL_VALIDATION IO_CANCEL_PENDING_REQUEST IO_DESTROY_VALIDATION"),
    "io-uring-register": ("portable-differential", "pass", "FILES_COUNT_LIMITS"),
    "io-uring-register-opcodes": ("portable-differential", "pass", "OPCODE_RANGE BLIND_DISPATCH AUXILIARY_RECORDS EVENTFD_DESCRIPTOR RESOURCE_RECORDS"),
    "io-uring-setup-batch": ("portable-differential", "pass", "SETUP_FLAGS BATCH_STOP SUBMIT_ALL"),
    "console_integrity": ("raw-differential", "pass", "INTERLEAVED_WRITERS"),
    "futex-abi-retry-write-fault": ("portable-differential", "pass", "LOCK_PI_COW UNLOCK_PI_COW LOCK_PI_RO_EFAULT UNLOCK_PI_RO_EFAULT WAKE_OP_COW WAKE_OP_RO_EFAULT CMP_REQUEUE_PI_COW CMP_REQUEUE_PI_RO_EFAULT"),
    "ustat": ("raw-differential", "pass", "VALID_DEVICE_FILLS_COUNTERS NULL_BUF_EFAULT UNKNOWN_DEVICE_EINVAL UNKNOWN_DEVICE_BEFORE_COPYOUT"),
    "sysinfo": ("raw-differential", "pass", "FIELD_CONSISTENCY NULL_BUF_EFAULT BAD_PTR_EFAULT"),
    "uname": ("raw-differential", "pass", "PERSONALITY_ACCEPTS_ANY_PATTERN NATIVE_RESULT PER_LINUX32_MACHINE_OVERRIDE UNAME26_RELEASE_OVERRIDE ADDR_NO_RANDOMIZE_LEAVES_UNAME UNAME_NULL_BUF_EFAULT"),
    "clock-abi": ("portable-differential", "pass", "MONOTONIC_EPOCH TIMESPEC_NORMALIZED BOOTTIME_NOT_BELOW_MONOTONIC REALTIME_WALL_CLOCK UPTIME_IS_BOOTTIME MONOTONIC_ADVANCES RAW_TRACKS_MONOTONIC SLEEP_ADVANCES_MONOTONIC"),
    "brk": ("raw-differential", "pass", "BREAK_ALIGNMENT SHRINK_KEEPS_BREAK GROW_INTO_HOLE GUARD_GAP_BOUNDARY"),
    "mmap": ("raw-differential", "pass", "ANON_OFFSET_IGNORED PROT_GROWSDOWN_UP DROPPABLE_MATRIX LOCKED_LIMIT_ERRNOS MLOCK_RLIMIT_ENOMEM SHARED_VALIDATE_FLAG_MASK RLIMIT_DATA_GROWTH"),
    "madvise": ("raw-differential", "pass", "DONTNEED_LOCKED REMOVE_BY_MAPPING_TYPE FREE_LOCKED_EINVAL UNAVAILABLE_ADVICES GUARD_AND_DONTDUMP WIPEONFORK_HOLE DROPPABLE_KEEPONFORK_EINVAL DROPPABLE_DODUMP_EINVAL DROPPABLE_PAGEOUT_DROPS PLAIN_PAGEOUT_KEEPS DROPPABLE_UFFDIO_REGISTER_REFUSED"),
    "msync": ("raw-differential", "pass", "PARTIAL_LOCK_EBUSY PREFIX_FLUSHED_BEFORE_EBUSY"),
    "process-mrelease": ("raw-differential", "pass", "SELF_IDENTIFIERS_EINVAL NON_PIDFD_EBADF PARTIAL_THREAD_EXIT_EINVAL"),
})
CONTRACTS.update({
    "rt_sigprocmask": ("raw-differential", "pass", "SIZE_BEFORE_POINTER COPY_BEFORE_HOW QUERY_IGNORES_HOW KILL_STOP_DROPPED_AND_COMPOSED ALIASING_ENTRY_SNAPSHOT OLD_FAULT_AFTER_COMMIT"),
    "rt_sigreturn": ("raw-differential", "pass", "FRAME_MASK_RESTORED BAD_FRAME_FATAL_SIGSEGV"),
    "pause": ("raw-differential", "pass", "EINTR_AFTER_HANDLER FATAL_SIGNAL_TERMINATES_WAITER"),
    "getpid": ("raw-differential", "pass", "getpid-main-tid-equals-pid getpid-thread-shares-tgid getpid-child-fork getpid-child-own-identity getpid-child-distinct-from-parent getpid-pidns-init-is-one"),
    "kill": ("raw-differential", "pass", "INT_MIN_ESRCH LOOKUP_BEFORE_SIGNO NULL_SIGNAL_PROBES SI_USER_SENDER_RECORDED PROCESS_GROUP_DELIVERY REAPED_TARGET_ESRCH"),
    "getppid": ("raw-differential", "pass", "getppid-child-fork getppid-child-sees-parent getppid-main-parent-alive getppid-thread-shares-parent getppid-pidns-invisible-parent-zero getppid-orphan-fork getppid-orphan-reparented-to-init"),
    "getpgrp": ("raw-differential", "pass", "getpgrp-matches-getpgid-zero getpgrp-child-fork getpgrp-child-inherits-group getpgrp-child-own-group getpgrp-parent-observes-child-group"),
    "setsid": ("raw-differential", "pass", "setsid-child-fork setsid-inherits-parent-session setsid-returns-new-session-id setsid-parent-observes-new-session setsid-twice-eperm"),
    "setreuid": ("raw-differential", "pass", "setreuid-baseline-root setreuid-sentinel-pair-noop setreuid-real-change-keeps-effective setreuid-privileged-restore setreuid-effective-change-sets-saved setreuid-restore-after-effective setreuid-drop-all-identities setreuid-unprivileged-real-refused setreuid-unprivileged-effective-refused setreuid-reachable-ids-allowed"),
    "setregid": ("raw-differential", "pass", "setregid-baseline-root setregid-sentinel-pair-noop setregid-real-change-keeps-effective setregid-privileged-restore setregid-effective-change-sets-saved setregid-restore-after-effective setregid-drop-all-identities setregid-group-capability-follows-uid setregid-saved-identity-unchanged setregid-privileged-restore-before-drop setregid-drop-uid-keeps-gids setregid-unprivileged-real-refused setregid-unprivileged-effective-refused setregid-reachable-ids-allowed"),
    "setresuid": ("raw-differential", "pass", "setresuid-baseline-root setresuid-all-sentinels-noop setresuid-effective-only-change setresuid-privileged-restore setresuid-real-only-change setresuid-restore-after-real setresuid-drop-all-identities setresuid-unprivileged-effective-refused setresuid-unprivileged-real-refused setresuid-reachable-ids-allowed"),
    "setresgid": ("raw-differential", "pass", "setresgid-baseline-root setresgid-all-sentinels-noop setresgid-effective-only-change setresgid-privileged-restore setresgid-real-only-change setresgid-restore-after-real setresgid-drop-all-identities setresgid-group-capability-follows-uid setresgid-saved-identity-moved-by-request setresgid-privileged-restore-before-drop setresgid-drop-uid-keeps-gids setresgid-unprivileged-effective-refused setresgid-unprivileged-real-refused setresgid-reachable-ids-allowed"),
    "getpgid": ("raw-differential", "pass", "getpgid-zero-is-caller getpgid-self-by-pid getpgid-missing-esrch getpgid-child-fork getpgid-named-child getpgid-child-self-report getpgid-zombie-fork getpgid-zombie-observe getpgid-zombie-reports-group"),
    "getsid": ("raw-differential", "pass", "getsid-zero-is-caller getsid-missing-esrch getsid-child-fork getsid-child-new-session getsid-parent-observes-child-session getsid-child-session-differs-from-parent getsid-zombie-fork getsid-zombie-observe getsid-zombie-reports-session"),
    "rt_sigpending": ("raw-differential", "pass", "SIZE_ABOVE_SET_EINVAL ZERO_SIZE_NO_COPY SHORT_SIZE_PARTIAL_COPY BLOCKED_PENDING_VISIBLE FAULT_PRESERVES_PENDING DELIVERED_CLEARS_PENDING"),
    "rt_sigtimedwait": ("raw-differential", "pass", "SIZE_BEFORE_COPY COPY_BEFORE_TIMEOUT INVALID_TIMEOUT_EINVAL EMPTY_SELECTION_EAGAIN DEQUEUE_PENDING_SIGINFO INFO_FAULT_AFTER_DEQUEUE TIMEOUT_EXPIRES_EAGAIN"),
    "rt_sigqueueinfo": ("raw-differential", "pass", "COPY_BEFORE_TARGET IMPERSONATION_BEFORE_LOOKUP QUEUED_RECORD_VERBATIM INVALID_SIGNO_EINVAL IMPERSONATION_BEFORE_SIGNO"),
    "rt_sigsuspend": ("raw-differential", "pass", "SIZE_AND_COPY_RULES ATOMIC_SWAP_EINTR RESTORES_CALLER_MASK"),
    "gettid": ("raw-differential", "pass", "gettid-main-equals-pid gettid-thread-unique gettid-thread-addressable gettid-thread-gone-esrch gettid-child-fork gettid-child-single-threaded"),
    "tkill": ("raw-differential", "pass", "NONPOSITIVE_TID_EINVAL LOOKUP_BEFORE_SIGNO NULL_SIGNAL_PROBES THREAD_PRIVATE_DELIVERY"),
    "set_tid_address": ("raw-differential", "pass", "set_tid_address-returns-visible-tid set_tid_address-unprobed-address set_tid_address-thread-clone set_tid_address-thread-exit-clears-word set_tid_address-thread-exit-wakes-futex set_tid_address-process-exit-fork set_tid_address-process-exit-keeps-word"),
    "tgkill": ("raw-differential", "pass", "NONPOSITIVE_IDS_EINVAL LOOKUP_BEFORE_SIGNO TGID_MUST_MATCH_TARGET NULL_SIGNAL_PROBE SI_TKILL_RECORD"),
})

CONTRACTS.update({
    "mount-descriptors": ("raw-differential", "pass", "FSOPEN_CLOEXEC_DESCRIPTOR FSOPEN_FLAGS_BEFORE_NAME FSOPEN_NAME_ADMISSION FSOPEN_UNPRIVILEGED_EPERM MOVE_MOUNT_FLAGS_BEFORE_PATHS MOVE_MOUNT_TARGET_BEFORE_SOURCE MOVE_MOUNT_EMPTY_PATH_DESCRIPTOR MOVE_MOUNT_PLACEMENT_TYPE MOVE_MOUNT_UNPRIVILEGED_EPERM MOVE_MOUNT_ATTACH_DETACHED MOVE_MOUNT_DETACH_RESTORES MOUNT_SETATTR_SHAPE_BEFORE_COPY MOUNT_SETATTR_ATTR_COPY MOUNT_SETATTR_NOOP_SKIPS_PATH MOUNT_SETATTR_ATTRIBUTE_RULES MOUNT_SETATTR_TRAILING_BYTES MOUNT_SETATTR_MOUNT_ROOT_ONLY MOUNT_SETATTR_UNPRIVILEGED_EPERM MOUNT_SETATTR_PATH_ADMISSION MOUNT_SETATTR_DETACHED_RDONLY MOUNT_SETATTR_DETACHED_CLEAR LISTMOUNT_FLAGS_AND_COUNT LISTMOUNT_REQUEST_COPY LISTMOUNT_REQUEST_IDENTITY LISTMOUNT_ROOT_FORWARD_REVERSE LISTMOUNT_STATMOUNT_IDENTITY LISTMOUNT_CURSOR LISTMOUNT_ATTACH_OBSERVED"),
})

CONTRACTS.update({
    "migrate-pages": ("raw-differential", "pass", "EMPTY_NEW_MASK_EINVAL MAXNODE_BOUND EMPTY_MASK_DOES_NOT_SKIP_TARGET_LOOKUP MASK_VALIDATION_PRECEDES_TARGET_LOOKUP SINGLE_NODE_MIGRATION_SUCCEEDS"),
    "set-mempolicy-home-node": ("raw-differential", "pass", "ALIGNMENT_AND_FLAGS_FIRST OFFLINE_NODE_EINVAL EMPTY_RANGE_SUCCEEDS_EARLY UNPOLICED_RANGE_ENOENT"),
})

CONTRACTS.update({
    "ioperm": ("raw-differential", "pass", "RANGE_VALIDATION_IS_UNSIGNED GRANT_AND_REVOKE"),
})

CONTRACTS.update({
    "vector-io": ("raw-differential", "pass", "POSITION_TRAVELS_IN_POS_L POS_H_IS_IGNORED OFFSET_HALVES_ARE_COMBINED IOVCNT_UIO_MAXIOV_BOUND ZERO_IOVCNT_SUCCEEDS OFFSET_BEFORE_DESCRIPTOR COPY_FILE_RANGE_FLAG_MASK COPY_FILE_RANGE_ZERO_LENGTH_SUCCEEDS COPY_FILE_RANGE_OVERLAP_EINVAL"),
})

CONTRACTS.update({"ptrace-registers": ("raw-differential", "pass", "REGISTER_AND_FP_MUTATION")})

CONTRACTS.update({"ptrace-listen": ("raw-differential", "pass", "LISTEN_RETRAP_AND_DEFERRED_INTERRUPT")})

CONTRACTS.update({"ptrace-syscall": ("raw-differential", "pass", "ENTRY_EXIT_MUTATION_AND_EMULATION")})

CONTRACTS.update({"ptrace-step": ("raw-differential", "pass", "INSTRUCTION_SYSCALL_AND_EMULATION_STEPS")})

CONTRACTS.update({"ptrace-fork": ("raw-differential", "pass", "AUTOMATIC_INHERITANCE_AND_INITIAL_CHILD_STOP")})

CONTRACTS.update({"ptrace-stop-ready": ("raw-differential", "pass", "REPORT_PRECEDES_NO_FURTHER_USER_EFFECTS")})

CONTRACTS.update({"ptrace-exec": ("raw-differential", "pass", "EVENT_LEGACY_AND_SEIZED_EXEC_PROTOCOL")})

CONTRACTS.update({"ptrace-breakpoint": ("raw-differential", "pass", "PRIVATE_TEXT_PATCH_TRAP_STEP_AND_RESTORE")})

CONTRACTS.update({"ptrace-exit": ("raw-differential", "pass", "TRACER_FIRST_EXIT_WNOWAIT_AND_NATURAL_PARENT_HANDOFF")})

CONTRACTS.update({"ptrace-threads": ("raw-differential", "pass", "TASK_EXACT_STOP_REGISTERS_RESUME_AND_EXIT")})

CONTRACTS.update({
    "priority-access": ("raw-differential", "pass", "INVALID_MODE UNREADABLE_NAME EMPTY_NAME INVALID_MODE_AND_UNREADABLE_NAME INVALID_MODE_AND_EMPTY_NAME"),
    "priority-cachestat": ("raw-differential", "pass", "MISSING_FD UNREADABLE_CACHE_RANGE NONZERO_CACHE_FLAGS UNWRITABLE_CACHESTAT MISSING_FD_AND_UNREADABLE_CACHE_RANGE MISSING_FD_AND_NONZERO_CACHE_FLAGS MISSING_FD_AND_UNWRITABLE_CACHESTAT UNREADABLE_CACHE_RANGE_AND_NONZERO_CACHE_FLAGS NONZERO_CACHE_FLAGS_AND_UNWRITABLE_CACHESTAT"),
    "priority-clock_getres": ("raw-differential", "pass", "INVALID_CLOCK UNWRITABLE_RESOLUTION INVALID_CLOCK_AND_UNWRITABLE_RESOLUTION"),
    "priority-clock_gettime": ("raw-differential", "pass", "INVALID_CLOCK UNWRITABLE_RESOLUTION INVALID_CLOCK_AND_UNWRITABLE_RESOLUTION"),
    "priority-clock_nanosleep": ("raw-differential", "pass", "INVALID_CLOCK UNSLEEPABLE_CLOCK UNREADABLE_SLEEP INVALID_SLEEP INVALID_CLOCK_AND_UNREADABLE_SLEEP UNSLEEPABLE_CLOCK_AND_UNREADABLE_SLEEP UNSLEEPABLE_CLOCK_AND_INVALID_SLEEP"),
    "priority-close": ("raw-differential", "pass", "MISSING_FD"),
    "priority-creat": ("raw-differential", "pass", "FULL_TABLE UNREADABLE_NAME EMPTY_NAME FULL_TABLE_AND_UNREADABLE_NAME FULL_TABLE_AND_EMPTY_NAME"),
    "priority-dup": ("raw-differential", "pass", "MISSING_SOURCE_FD FULL_TABLE MISSING_SOURCE_FD_AND_FULL_TABLE"),
    "priority-dup3": ("raw-differential", "pass", "INVALID_FD_FLAGS SAME_DUP_FD INVALID_NEW_FD MISSING_SOURCE_FD INVALID_FD_FLAGS_AND_INVALID_NEW_FD INVALID_FD_FLAGS_AND_MISSING_SOURCE_FD"),
    "priority-epoll_create": ("raw-differential", "pass", "NONPOSITIVE_EPOLL_SIZE FULL_TABLE NONPOSITIVE_EPOLL_SIZE_AND_FULL_TABLE"),
    "priority-epoll_create1": ("raw-differential", "pass", "INVALID_FD_FLAGS FULL_TABLE INVALID_FD_FLAGS_AND_FULL_TABLE"),
    "priority-eventfd": ("raw-differential", "pass", "FULL_TABLE"),
    "priority-eventfd2": ("raw-differential", "pass", "INVALID_FD_FLAGS FULL_TABLE INVALID_FD_FLAGS_AND_FULL_TABLE"),
    "priority-faccessat": ("raw-differential", "pass", "INVALID_MODE UNREADABLE_NAME EMPTY_NAME INVALID_MODE_AND_UNREADABLE_NAME INVALID_MODE_AND_EMPTY_NAME"),
    "priority-faccessat2": ("raw-differential", "pass", "INVALID_MODE INVALID_AT_FLAGS UNREADABLE_NAME EMPTY_NAME INVALID_MODE_AND_UNREADABLE_NAME INVALID_MODE_AND_EMPTY_NAME INVALID_AT_FLAGS_AND_UNREADABLE_NAME INVALID_AT_FLAGS_AND_EMPTY_NAME"),
    "priority-fchdir": ("raw-differential", "pass", "MISSING_FD NOT_DIR_FD"),
    "priority-fcntl": ("raw-differential", "pass", "MISSING_FD UNSUPPORTED_FCNTL_CMD MISSING_FD_AND_UNSUPPORTED_FCNTL_CMD"),
    "priority-fdatasync": ("raw-differential", "pass", "MISSING_FD NON_FSYNC_FD"),
    "priority-fstat": ("raw-differential", "pass", "MISSING_FD UNWRITABLE_STAT MISSING_FD_AND_UNWRITABLE_STAT"),
    "priority-fstatfs": ("raw-differential", "pass", "MISSING_FD UNWRITABLE_STATFS MISSING_FD_AND_UNWRITABLE_STATFS"),
    "priority-fsync": ("raw-differential", "pass", "MISSING_FD NON_FSYNC_FD"),
    "priority-ftruncate": ("raw-differential", "pass", "NEGATIVE_LENGTH MISSING_FD NOT_REGULAR_FD NEGATIVE_LENGTH_AND_MISSING_FD"),
    "priority-getcpu": ("raw-differential", "pass", "UNWRITABLE_CPU"),
    "priority-getcwd": ("raw-differential", "pass", "SHORT_CWD_BUFFER UNWRITABLE_CWD SHORT_CWD_BUFFER_AND_UNWRITABLE_CWD"),
    "priority-getdents": ("raw-differential", "pass", "MISSING_FD NOT_DIR_FD SHORT_DIRENT_BUFFER UNWRITABLE_DIRENT MISSING_FD_AND_SHORT_DIRENT_BUFFER MISSING_FD_AND_UNWRITABLE_DIRENT NOT_DIR_FD_AND_SHORT_DIRENT_BUFFER NOT_DIR_FD_AND_UNWRITABLE_DIRENT SHORT_DIRENT_BUFFER_AND_UNWRITABLE_DIRENT"),
    "priority-getdents64": ("raw-differential", "pass", "MISSING_FD NOT_DIR_FD SHORT_DIRENT_BUFFER UNWRITABLE_DIRENT MISSING_FD_AND_SHORT_DIRENT_BUFFER MISSING_FD_AND_UNWRITABLE_DIRENT NOT_DIR_FD_AND_SHORT_DIRENT_BUFFER NOT_DIR_FD_AND_UNWRITABLE_DIRENT SHORT_DIRENT_BUFFER_AND_UNWRITABLE_DIRENT"),
    "priority-getgroups": ("raw-differential", "pass", "NEGATIVE_GROUP_COUNT"),
    "priority-getitimer": ("raw-differential", "pass", "INVALID_ITIMER UNWRITABLE_ITIMER INVALID_ITIMER_AND_UNWRITABLE_ITIMER"),
    "priority-getpgid": ("raw-differential", "pass", "MISSING_PID"),
    "priority-getpriority": ("raw-differential", "pass", "INVALID_PRIORITY_SELECTOR MISSING_PRIORITY_PID INVALID_PRIORITY_SELECTOR_AND_MISSING_PRIORITY_PID"),
    "priority-getrandom": ("raw-differential", "pass", "INVALID_FD_FLAGS CONFLICTING_RANDOM_FLAGS UNWRITABLE_RANDOM INVALID_FD_FLAGS_AND_UNWRITABLE_RANDOM CONFLICTING_RANDOM_FLAGS_AND_UNWRITABLE_RANDOM"),
    "priority-getresgid": ("raw-differential", "pass", "UNWRITABLE_RGID UNWRITABLE_EGID UNWRITABLE_SGID"),
    "priority-getresuid": ("raw-differential", "pass", "UNWRITABLE_RUID UNWRITABLE_EUID UNWRITABLE_SUID"),
    "priority-getrlimit": ("raw-differential", "pass", "INVALID_RESOURCE UNWRITABLE_RLIMIT INVALID_RESOURCE_AND_UNWRITABLE_RLIMIT"),
    "priority-getrusage": ("raw-differential", "pass", "INVALID_WHO UNWRITABLE_USAGE INVALID_WHO_AND_UNWRITABLE_USAGE"),
    "priority-getsid": ("raw-differential", "pass", "MISSING_PID"),
    "priority-gettimeofday": ("raw-differential", "pass", "UNWRITABLE_TIMEVAL UNWRITABLE_TIMEZONE"),
    "priority-inotify_init1": ("raw-differential", "pass", "INVALID_FD_FLAGS FULL_TABLE INVALID_FD_FLAGS_AND_FULL_TABLE"),
    "priority-lseek": ("raw-differential", "pass", "MISSING_FD INVALID_WHENCE NONSEEKABLE_FD MISSING_FD_AND_INVALID_WHENCE INVALID_WHENCE_AND_NONSEEKABLE_FD"),
    "priority-lstat": ("raw-differential", "pass", "UNREADABLE_NAME EMPTY_NAME UNWRITABLE_STAT EMPTY_NAME_AND_UNWRITABLE_STAT"),
    "priority-memfd_create": ("raw-differential", "pass", "INVALID_FD_FLAGS CONFLICTING_MEMFD_FLAGS UNREADABLE_MEMFD_NAME LONG_MEMFD_NAME FULL_TABLE INVALID_FD_FLAGS_AND_UNREADABLE_MEMFD_NAME INVALID_FD_FLAGS_AND_FULL_TABLE CONFLICTING_MEMFD_FLAGS_AND_UNREADABLE_MEMFD_NAME CONFLICTING_MEMFD_FLAGS_AND_FULL_TABLE UNREADABLE_MEMFD_NAME_AND_FULL_TABLE LONG_MEMFD_NAME_AND_FULL_TABLE"),
    "priority-nanosleep": ("raw-differential", "pass", "UNREADABLE_SLEEP INVALID_SLEEP"),
    "priority-newfstatat": ("raw-differential", "pass", "INVALID_STAT_FLAG UNREADABLE_NAME EMPTY_NAME UNWRITABLE_STAT INVALID_STAT_FLAG_AND_UNREADABLE_NAME INVALID_STAT_FLAG_AND_EMPTY_NAME INVALID_STAT_FLAG_AND_UNWRITABLE_STAT EMPTY_NAME_AND_UNWRITABLE_STAT"),
    "priority-open": ("raw-differential", "pass", "CREATE_DIRECTORY FULL_TABLE UNREADABLE_NAME EMPTY_NAME CREATE_DIRECTORY_AND_FULL_TABLE CREATE_DIRECTORY_AND_UNREADABLE_NAME CREATE_DIRECTORY_AND_EMPTY_NAME FULL_TABLE_AND_UNREADABLE_NAME FULL_TABLE_AND_EMPTY_NAME"),
    "priority-openat": ("raw-differential", "pass", "CREATE_DIRECTORY FULL_TABLE UNREADABLE_NAME EMPTY_NAME CREATE_DIRECTORY_AND_FULL_TABLE CREATE_DIRECTORY_AND_UNREADABLE_NAME CREATE_DIRECTORY_AND_EMPTY_NAME FULL_TABLE_AND_UNREADABLE_NAME FULL_TABLE_AND_EMPTY_NAME"),
    "priority-pidfd_open": ("raw-differential", "pass", "INVALID_FD_FLAGS NONPOSITIVE_PID MISSING_PID FULL_TABLE INVALID_FD_FLAGS_AND_MISSING_PID INVALID_FD_FLAGS_AND_FULL_TABLE NONPOSITIVE_PID_AND_FULL_TABLE MISSING_PID_AND_FULL_TABLE"),
    "priority-pipe": ("raw-differential", "pass", "FULL_TABLE UNWRITABLE_FD_PAIR FULL_TABLE_AND_UNWRITABLE_FD_PAIR"),
    "priority-pipe2": ("raw-differential", "pass", "INVALID_FD_FLAGS FULL_TABLE UNWRITABLE_FD_PAIR INVALID_FD_FLAGS_AND_FULL_TABLE INVALID_FD_FLAGS_AND_UNWRITABLE_FD_PAIR FULL_TABLE_AND_UNWRITABLE_FD_PAIR"),
    "priority-poll": ("raw-differential", "pass", "UNREADABLE_POLLFDS"),
    "priority-ppoll": ("raw-differential", "pass", "UNREADABLE_POLL_TIMEOUT INVALID_POLL_TIMEOUT WRONG_SIGSET_SIZE UNREADABLE_POLL_SIGSET UNREADABLE_POLLFDS UNREADABLE_POLL_TIMEOUT_AND_WRONG_SIGSET_SIZE INVALID_POLL_TIMEOUT_AND_UNREADABLE_POLL_SIGSET INVALID_POLL_TIMEOUT_AND_UNREADABLE_POLLFDS WRONG_SIGSET_SIZE_AND_UNREADABLE_POLL_SIGSET WRONG_SIGSET_SIZE_AND_UNREADABLE_POLLFDS"),
    "priority-pread64": ("raw-differential", "pass", "NEGATIVE_OFFSET MISSING_FD NONSEEKABLE_FD NEGATIVE_OFFSET_AND_MISSING_FD NEGATIVE_OFFSET_AND_NONSEEKABLE_FD"),
    "priority-prlimit64": ("raw-differential", "pass", "UNREADABLE_NEW_RLIMIT MISSING_PID INVALID_RESOURCE UNWRITABLE_OLD_RLIMIT UNREADABLE_NEW_RLIMIT_AND_MISSING_PID UNREADABLE_NEW_RLIMIT_AND_INVALID_RESOURCE MISSING_PID_AND_INVALID_RESOURCE MISSING_PID_AND_UNWRITABLE_OLD_RLIMIT INVALID_RESOURCE_AND_UNWRITABLE_OLD_RLIMIT"),
    "priority-pwrite64": ("raw-differential", "pass", "NEGATIVE_OFFSET MISSING_FD NONSEEKABLE_FD NEGATIVE_OFFSET_AND_MISSING_FD NEGATIVE_OFFSET_AND_NONSEEKABLE_FD"),
    "priority-readlink": ("raw-differential", "pass", "EMPTY_READLINK_BUFFER UNREADABLE_NAME REGULAR_PATH EMPTY_READLINK_BUFFER_AND_UNREADABLE_NAME"),
    "priority-readlinkat": ("raw-differential", "pass", "EMPTY_READLINK_BUFFER UNREADABLE_NAME REGULAR_PATH EMPTY_READLINK_BUFFER_AND_UNREADABLE_NAME"),
    "priority-readv": ("raw-differential", "pass", "MISSING_FD TOO_MANY_IOVECS UNREADABLE_IOVECS SIGNED_NEGATIVE_IOV_LEN MISSING_FD_AND_TOO_MANY_IOVECS MISSING_FD_AND_UNREADABLE_IOVECS MISSING_FD_AND_SIGNED_NEGATIVE_IOV_LEN TOO_MANY_IOVECS_AND_UNREADABLE_IOVECS"),
    "priority-rt_sigaction": ("raw-differential", "pass", "WRONG_SIGSET_SIZE UNREADABLE_ACTION INVALID_SIGNAL UNWRITABLE_ACTION WRONG_SIGSET_SIZE_AND_UNREADABLE_ACTION WRONG_SIGSET_SIZE_AND_UNWRITABLE_ACTION UNREADABLE_ACTION_AND_INVALID_SIGNAL INVALID_SIGNAL_AND_UNWRITABLE_ACTION"),
    "priority-rt_sigpending": ("raw-differential", "pass", "OVERSIZE_OUTPUT_MASK UNWRITABLE_MASK OVERSIZE_OUTPUT_MASK_AND_UNWRITABLE_MASK"),
    "priority-rt_sigprocmask": ("raw-differential", "pass", "WRONG_SIGSET_SIZE UNREADABLE_NEW_SIGSET INVALID_SIGMASK_OPERATION UNWRITABLE_OLD_SIGSET WRONG_SIGSET_SIZE_AND_UNREADABLE_NEW_SIGSET WRONG_SIGSET_SIZE_AND_UNWRITABLE_OLD_SIGSET UNREADABLE_NEW_SIGSET_AND_INVALID_SIGMASK_OPERATION INVALID_SIGMASK_OPERATION_AND_UNWRITABLE_OLD_SIGSET"),
    "priority-rt_sigtimedwait": ("raw-differential", "pass", "WRONG_SIGSET_SIZE UNREADABLE_WAIT_SIGSET UNREADABLE_WAIT_TIMEOUT INVALID_WAIT_TIMEOUT WRONG_SIGSET_SIZE_AND_UNREADABLE_WAIT_SIGSET WRONG_SIGSET_SIZE_AND_UNREADABLE_WAIT_TIMEOUT UNREADABLE_WAIT_SIGSET_AND_INVALID_WAIT_TIMEOUT"),
    "priority-sched_get_priority_max": ("raw-differential", "pass", "UNSUPPORTED_SCHED_POLICY"),
    "priority-sched_get_priority_min": ("raw-differential", "pass", "UNSUPPORTED_SCHED_POLICY"),
    "priority-sched_getaffinity": ("raw-differential", "pass", "MISALIGNED_AFFINITY_SIZE MISSING_PID UNWRITABLE_AFFINITY MISALIGNED_AFFINITY_SIZE_AND_MISSING_PID MISALIGNED_AFFINITY_SIZE_AND_UNWRITABLE_AFFINITY MISSING_PID_AND_UNWRITABLE_AFFINITY"),
    "priority-sched_getattr": ("raw-differential", "pass", "MISSING_SCHED_ATTRS MISSING_PID UNWRITABLE_SCHED_ATTRS MISSING_SCHED_ATTRS_AND_MISSING_PID MISSING_PID_AND_UNWRITABLE_SCHED_ATTRS"),
    "priority-sched_getparam": ("raw-differential", "pass", "NULL_SCHED_PARAM MISSING_PID UNWRITABLE_SCHED_PARAM NULL_SCHED_PARAM_AND_MISSING_PID MISSING_PID_AND_UNWRITABLE_SCHED_PARAM"),
    "priority-sched_getscheduler": ("raw-differential", "pass", "NEGATIVE_PID MISSING_PID"),
    "priority-sched_rr_get_interval": ("raw-differential", "pass", "NEGATIVE_PID MISSING_PID UNWRITABLE_INTERVAL NEGATIVE_PID_AND_UNWRITABLE_INTERVAL MISSING_PID_AND_UNWRITABLE_INTERVAL"),
    "priority-select": ("raw-differential", "pass", "UNREADABLE_SELECT_TIMEOUT INVALID_SELECT_TIMEOUT NEGATIVE_SELECT_NFDS UNREADABLE_SELECT_FDSET UNREADABLE_SELECT_TIMEOUT_AND_NEGATIVE_SELECT_NFDS INVALID_SELECT_TIMEOUT_AND_UNREADABLE_SELECT_FDSET NEGATIVE_SELECT_NFDS_AND_UNREADABLE_SELECT_FDSET"),
    "priority-setitimer": ("raw-differential", "pass", "UNREADABLE_ITIMER INVALID_ITIMER_VALUE INVALID_ITIMER UNWRITABLE_OLD_ITIMER UNREADABLE_ITIMER_AND_INVALID_ITIMER INVALID_ITIMER_VALUE_AND_UNWRITABLE_OLD_ITIMER INVALID_ITIMER_AND_UNWRITABLE_OLD_ITIMER"),
    "priority-sigaltstack": ("raw-differential", "pass", "UNREADABLE_ALTSTACK INVALID_ALTSTACK_FLAGS TINY_ALTSTACK UNWRITABLE_ALTSTACK INVALID_ALTSTACK_FLAGS_AND_UNWRITABLE_ALTSTACK TINY_ALTSTACK_AND_UNWRITABLE_ALTSTACK"),
    "priority-signalfd": ("raw-differential", "pass", "WRONG_SIGNAL_SIZE UNREADABLE_MASK FULL_TABLE WRONG_SIGNAL_SIZE_AND_UNREADABLE_MASK WRONG_SIGNAL_SIZE_AND_FULL_TABLE UNREADABLE_MASK_AND_FULL_TABLE"),
    "priority-signalfd4": ("raw-differential", "pass", "WRONG_SIGNAL_SIZE UNREADABLE_MASK INVALID_FD_FLAGS FULL_TABLE WRONG_SIGNAL_SIZE_AND_UNREADABLE_MASK WRONG_SIGNAL_SIZE_AND_FULL_TABLE UNREADABLE_MASK_AND_INVALID_FD_FLAGS UNREADABLE_MASK_AND_FULL_TABLE INVALID_FD_FLAGS_AND_FULL_TABLE"),
    "priority-socket": ("raw-differential", "pass", "INVALID_SOCKET_BITS INVALID_SOCKET_FAMILY INVALID_SOCKET_TYPE FULL_TABLE INVALID_SOCKET_BITS_AND_INVALID_SOCKET_FAMILY INVALID_SOCKET_BITS_AND_FULL_TABLE INVALID_SOCKET_FAMILY_AND_INVALID_SOCKET_TYPE INVALID_SOCKET_FAMILY_AND_FULL_TABLE INVALID_SOCKET_TYPE_AND_FULL_TABLE"),
    "priority-socketpair": ("raw-differential", "pass", "INVALID_SOCKET_BITS FULL_TABLE UNWRITABLE_SOCKET_PAIR INVALID_SOCKET_FAMILY INVALID_SOCKET_TYPE INVALID_SOCKET_BITS_AND_FULL_TABLE INVALID_SOCKET_BITS_AND_UNWRITABLE_SOCKET_PAIR INVALID_SOCKET_BITS_AND_INVALID_SOCKET_FAMILY FULL_TABLE_AND_UNWRITABLE_SOCKET_PAIR FULL_TABLE_AND_INVALID_SOCKET_FAMILY FULL_TABLE_AND_INVALID_SOCKET_TYPE UNWRITABLE_SOCKET_PAIR_AND_INVALID_SOCKET_FAMILY UNWRITABLE_SOCKET_PAIR_AND_INVALID_SOCKET_TYPE INVALID_SOCKET_FAMILY_AND_INVALID_SOCKET_TYPE"),
    "priority-stat": ("raw-differential", "pass", "UNREADABLE_NAME EMPTY_NAME UNWRITABLE_STAT EMPTY_NAME_AND_UNWRITABLE_STAT"),
    "priority-statfs": ("raw-differential", "pass", "UNREADABLE_PATHNAME EMPTY_PATHNAME UNWRITABLE_STATFS EMPTY_PATHNAME_AND_UNWRITABLE_STATFS"),
    "priority-statx": ("raw-differential", "pass", "STATX_RESERVED_MASK STATX_BAD_SYNC INVALID_FD_FLAGS UNREADABLE_NAME EMPTY_NAME UNWRITABLE_STATX STATX_RESERVED_MASK_AND_UNREADABLE_NAME STATX_RESERVED_MASK_AND_EMPTY_NAME STATX_RESERVED_MASK_AND_UNWRITABLE_STATX STATX_BAD_SYNC_AND_UNREADABLE_NAME STATX_BAD_SYNC_AND_EMPTY_NAME STATX_BAD_SYNC_AND_UNWRITABLE_STATX INVALID_FD_FLAGS_AND_UNREADABLE_NAME INVALID_FD_FLAGS_AND_EMPTY_NAME INVALID_FD_FLAGS_AND_UNWRITABLE_STATX EMPTY_NAME_AND_UNWRITABLE_STATX"),
    "priority-syncfs": ("raw-differential", "pass", "MISSING_FD"),
    "priority-sysinfo": ("raw-differential", "pass", "UNWRITABLE_SYSINFO"),
    "priority-timer_delete": ("raw-differential", "pass", "MISSING_TIMER"),
    "priority-timer_getoverrun": ("raw-differential", "pass", "MISSING_TIMER"),
    "priority-timer_gettime": ("raw-differential", "pass", "MISSING_TIMER UNWRITABLE_TIMER_SETTING MISSING_TIMER_AND_UNWRITABLE_TIMER_SETTING"),
    "priority-timerfd_create": ("raw-differential", "pass", "INVALID_FD_FLAGS INVALID_TIMER_CLOCK FULL_TIMER_TABLE INVALID_FD_FLAGS_AND_FULL_TIMER_TABLE INVALID_TIMER_CLOCK_AND_FULL_TIMER_TABLE"),
    "priority-timerfd_gettime": ("raw-differential", "pass", "MISSING_TIMER_FD NON_TIMER_FD UNWRITABLE_TIMER MISSING_TIMER_FD_AND_UNWRITABLE_TIMER NON_TIMER_FD_AND_UNWRITABLE_TIMER"),
    "priority-timerfd_settime": ("raw-differential", "pass", "UNREADABLE_NEW_TIMER INVALID_FD_FLAGS INVALID_TIMER_INTERVAL INVALID_TIMER_EXPIRATION MISSING_TIMER_FD NON_TIMER_FD UNWRITABLE_TIMER UNREADABLE_NEW_TIMER_AND_INVALID_FD_FLAGS UNREADABLE_NEW_TIMER_AND_MISSING_TIMER_FD UNREADABLE_NEW_TIMER_AND_NON_TIMER_FD INVALID_FD_FLAGS_AND_MISSING_TIMER_FD INVALID_FD_FLAGS_AND_UNWRITABLE_TIMER INVALID_TIMER_INTERVAL_AND_MISSING_TIMER_FD INVALID_TIMER_INTERVAL_AND_UNWRITABLE_TIMER INVALID_TIMER_EXPIRATION_AND_MISSING_TIMER_FD INVALID_TIMER_EXPIRATION_AND_UNWRITABLE_TIMER MISSING_TIMER_FD_AND_UNWRITABLE_TIMER NON_TIMER_FD_AND_UNWRITABLE_TIMER"),
    "priority-times": ("raw-differential", "pass", "UNWRITABLE_TMS"),
    "priority-truncate": ("raw-differential", "pass", "NEGATIVE_LENGTH DIRECTORY_PATH NONREGULAR_PATH NEGATIVE_LENGTH_AND_DIRECTORY_PATH"),
    "priority-uname": ("raw-differential", "pass", "UNWRITABLE_UTSNAME"),
    "priority-wait4": ("raw-differential", "pass", "INVALID_WAIT_OPTIONS MINIMUM_WAIT_PID ABSENT_WAIT_PID INVALID_WAIT_OPTIONS_AND_MINIMUM_WAIT_PID INVALID_WAIT_OPTIONS_AND_ABSENT_WAIT_PID"),
    "priority-writev": ("raw-differential", "pass", "MISSING_FD TOO_MANY_IOVECS UNREADABLE_IOVECS SIGNED_NEGATIVE_IOV_LEN MISSING_FD_AND_TOO_MANY_IOVECS MISSING_FD_AND_UNREADABLE_IOVECS MISSING_FD_AND_SIGNED_NEGATIVE_IOV_LEN TOO_MANY_IOVECS_AND_UNREADABLE_IOVECS"),
})

PROGRAM_CASES = {
    "errno-priority": (
        "priority-access", "priority-cachestat", "priority-clock_getres", "priority-clock_gettime",
        "priority-clock_nanosleep", "priority-close", "priority-creat",
        "priority-dup", "priority-dup3", "priority-epoll_create",
        "priority-epoll_create1", "priority-eventfd", "priority-eventfd2",
        "priority-faccessat", "priority-faccessat2", "priority-fchdir",
        "priority-fcntl", "priority-fdatasync", "priority-fstat",
        "priority-fstatfs", "priority-fsync", "priority-ftruncate",
        "priority-getcpu", "priority-getcwd", "priority-getdents", "priority-getdents64",
        "priority-getgroups", "priority-getitimer", "priority-getpgid",
        "priority-getpriority", "priority-getrandom", "priority-getresgid",
        "priority-getresuid", "priority-getrlimit", "priority-getrusage",
        "priority-getsid", "priority-gettimeofday", "priority-inotify_init1",
        "priority-lseek", "priority-lstat", "priority-memfd_create",
        "priority-nanosleep", "priority-newfstatat", "priority-open",
        "priority-openat", "priority-pidfd_open", "priority-pipe",
        "priority-pipe2", "priority-poll", "priority-ppoll",
        "priority-pread64", "priority-prlimit64", "priority-pwrite64",
        "priority-readlink", "priority-readlinkat", "priority-readv",
        "priority-rt_sigaction", "priority-rt_sigpending", "priority-rt_sigprocmask",
        "priority-rt_sigtimedwait", "priority-sched_get_priority_max", "priority-sched_get_priority_min",
        "priority-sched_getaffinity", "priority-sched_getattr", "priority-sched_getparam",
        "priority-sched_getscheduler", "priority-sched_rr_get_interval", "priority-select",
        "priority-setitimer", "priority-sigaltstack", "priority-signalfd",
        "priority-signalfd4", "priority-socket", "priority-socketpair",
        "priority-stat", "priority-statfs", "priority-statx",
        "priority-syncfs", "priority-sysinfo", "priority-timer_delete",
        "priority-timer_getoverrun", "priority-timer_gettime", "priority-timerfd_create",
        "priority-timerfd_gettime", "priority-timerfd_settime", "priority-times",
        "priority-truncate", "priority-uname", "priority-wait4",
        "priority-writev",
    ),
    "sysfs-catalog": ("sysfs",),
    "kexec-file-admission": ("kexec_file_load",),
    "shadow-stack": ("map_shadow_stack",),
    "security-boundary": ("seccomp", "userfaultfd", "bpf", "perf_event_open"),
    "mm-lifecycle": ("mremap", "remap_file_pages", "munlockall", "memfd_secret", "pkey_alloc", "pkey_mprotect", "pkey_free"),
    "task-admission": ("sched_yield", "kcmp", "uprobe", "uretprobe", "acct", "vhangup", "chroot"),
    "robust-list": ("set_robust_list", "get_robust_list", "exit"),
    "io-mpx": ("poll", "ppoll", "select", "pselect6", "epoll_create", "epoll_create1", "epoll_wait", "epoll_pwait", "epoll_pwait2"),
    "stat-family": ("stat", "lstat", "fstat", "statfs", "fstatfs"),
    "listns": ("listns",),
    "ptrace-threads": ("ptrace-threads",),
    "ptrace-exit": ("ptrace-exit",),
    "ptrace-breakpoint": ("ptrace-breakpoint",),
    "ptrace-exec": ("ptrace-exec",),
    "ptrace-stop-ready": ("ptrace-stop-ready",),
    "ptrace-fork": ("ptrace-fork",),
    "ptrace-step": ("ptrace-step",),
    "ptrace-syscall": ("ptrace-syscall",),
    "ptrace-listen": ("ptrace-listen",),
    "ptrace-registers": ("ptrace-registers",),
    "tty-job-control": ("tty-job-control",),
    "tty-termios": ("tty-termios",),
    "unix-write-credentials": ("unix-write-credentials",),
    "scheduler-basic": ('sched_getaffinity', 'sched_setaffinity', 'getcpu', 'sched_setparam', 'sched_setscheduler', 'sched_get_priority_max', 'sched_get_priority_min'),
    "fs-boundary": ("flock", "utimensat", "fallocate", "readahead", "inotify_add_watch", "signalfd4", "timerfd_settime", "utime", "utimes", "futimesat", "fchmodat2", "sync_file_range", "cachestat", "sync", "inotify_init", "inotify_init1", "inotify_rm_watch", "signalfd"),
    "eventfd": ("eventfd",), "creat": ("creat",), "time": ("time",),
    "umask": ("umask",), "native-ni": ("native-ni",),
    "fsattrs": ("setxattrat", "getxattrat", "listxattrat", "removexattrat", "file-getattr", "file-setattr", "open-tree-attr", "xattr-classic"),
    "mm-contracts": ("mprotect", "munmap", "mincore", "process-vm-readv", "process-vm-writev", "mseal", "mlock", "mlock2", "munlock", "process-madvise", "mlockall", "brk", "mmap", "madvise", "msync", "process-mrelease", "migrate-pages", "set-mempolicy-home-node"),
    "network-basic": ("network_bind", "network_connect", "network_getpeername", "network_sendto"),
    "signal-boundary": ("rt_sigaction", "sigaltstack", "rt_tgsigqueueinfo", "restart_syscall", "rt_sigprocmask", "rt_sigreturn", "pause", "kill", "rt_sigpending", "rt_sigtimedwait", "rt_sigqueueinfo", "rt_sigsuspend", "tkill", "tgkill"),
    "stat-access": ("access", "faccessat", "faccessat2", "newfstatat", "statx"),
    "socket-msg": ("socket_msg.send_flags", "socket_msg.sendmmsg_flags", "socket_msg.peek_waitall_tcp", "socket_msg.tcp_more", "socket_msg.compat_flag", "socket_msg.waitall_stream", "socket_msg.waitall_tcp", "socket_msg.waitall_datagram", "socket_msg.recvmmsg_deadline", "socket_msg.recvmmsg_waitforone"),
    "task-control": ("prctl-name", "prctl-timing", "prctl-auxv", "prctl-timer-restore-ids", "prctl-cfi", "arch_prctl", "iopl", "capset", "move_pages", "modify_ldt", "setpgid", "clone3", "ioperm"),
    "identity": ("identity-ids", "identity-switch", "identity-groups", "identity-fsids", "identity-limits", "identity-usage", "identity-personality", "identity-uts", "identity-pgid", "identity-setres", "identity-capget"),
    "fs-abi": ("fs-basic", "fs-path", "getcwd", "fcntl", "syslog", "reboot", "ioctl", "mount", "umount2", "pipe2", "syncfs", "preadv2", "pwritev2", "fallocate-mode", "tee", "vmsplice", "readahead-types", "pidfd-send-signal", "ustat", "sysinfo", "uname", "splice", "fifo-times", "vector-io"),
    "epoll-membarrier": ("epoll-membarrier",),
    "socket-provider": ("socket_creation_order", "socket_unix_creation", "socket_netlink_creation", "socket_netlink_policy", "socket_address_lengths", "socket_name_record", "socket_sol_socket_table", "socket_netlink_option_table", "socket_null_operations"),
    "lsm-abi": ("lsm-self-attr",),
    "time-abi": ("time-timer", "gettimeofday", "settimeofday", "settimeofday-unprivileged", "clock_settime", "clock_getres", "clock_nanosleep", "adjtimex", "clock_adjtime", "timer_create", "timer_getoverrun", "timerfd-alarm"),
    "wait-abi": ("wait4", "waitid", "sched_rr_get_interval", "sched_attr", "mempolicy", "sched_query", "setpriority", "getpriority", "exit_group", "ioprio", "ptrace_stop", "getpid", "getppid", "getpgrp", "setsid", "setreuid", "setregid", "setresuid", "setresgid", "getpgid", "getsid", "gettid", "set_tid_address"),
    "mount-api": ("open-tree", "fsconfig", "fsmount", "fspick", "statmount", "quotactl", "quotactl-fd", "pivot-root", "fanotify-init", "fanotify-mark", "mount-descriptors"),
    "keyring-random": ("keyring-random",),
    "landlock-abi": ("landlock-create", "landlock-add-rule", "landlock-restrict-self", "landlock-unix-resolve", "landlock-net-port"),
    "futex-abi": ("futex-abi-opcode", "futex-abi-wake-zero", "futex-abi-requeue", "futex-abi-pi-word", "futex-abi-pi-timeout", "futex-abi-waitv-numa", "futex-abi-requeue-pi-signal", "futex-abi-pi-signal", "futex-abi-futex2-flags", "futex-abi-requeue-pi", "futex-abi-retry-write-fault", "futex-abi-requeue-pi-owned", "futex-abi-requeue-pi-held", "futex-abi-requeue-pi-plain"),
    "sysadmin-abi": ("sysadmin-abi.ptrace-requests", "sysadmin-abi.unshare-flags", "sysadmin-abi.swap-flags", "sysadmin-abi.module-image", "sysadmin-abi.kexec-load"),
    "sysv-ipc": ("sysvipc-limits", "sysvipc-semget-bounds", "sysvipc-task-pid", "sysvipc-shmat-range", "sysvipc-ids", "sysvipc-stat", "sysvipc-info", "sysvipc-sem", "sysvipc-sem-undo", "sysvipc-sem-undo-unshare", "sysvipc-control", "sysvipc-shm-lock", "sysvipc-shm-hugetlb", "sysvipc-shm-dest", "sysvipc-errno", "sysvipc-msg", "sysvipc-owner", "sysvipc-record"),
    "posix-mqueue": ("mq_open", "mq_unlink", "mq_timedsend", "mq_timedreceive", "mq_notify", "mq_getsetattr"),
    "console-integrity": ("console_integrity",),
    "clock-abi": ("clock-abi",),
    "aio": ("aio", "io_pgetevents"),
    "rseq": ("rseq",),
    "fd-lifecycle": ("close-range", "legacy-open", "openat2", "name-to-handle-at", "open-by-handle-at", "pidfd-open", "pidfd-getfd"),
    "memfd-create": ("memfd-create",),
    "io-uring-register": ("io-uring-register",),
    "io-uring-register-opcodes": ("io-uring-register-opcodes",),
    "io-uring-setup-batch": ("io-uring-setup-batch",),
}
# Mount-only and mixed pidfd setns share the existing task-control program.
CONTRACTS.update({
    "setns": ("raw-differential", "pass", "MOUNT_CAPS_BEFORE_SHARED_FS MOUNT_ONLY_SHARED_FS_EINVAL PIDFD_MIXED_SET_PRIVATE_FS TARGET_AND_INSTALLED_ADMIN_DOMAINS PID_ANCESTRY_EINVAL PID_FOR_CHILDREN_REAL_IDENTITY"),
})
PROGRAM_CASES["task-control"] += ("setns",)

CONTRACTS["clone3"] = (
    "raw-differential", "pass", "FLAG_ADMISSION NEWTIME AUTOREAP EMPTY_MNTNS NNP_CHILD_ONLY_MONOTONIC PIDFD_AUTOKILL_FINAL_OFD",
)

CONTRACTS.update({
    "open-tree": ("raw-differential", "pass", "CLONE_CLOEXEC_IDENTITY READONLY_FILE_ROOT_EXEC_IDENTITY FLAG_BITS_BEFORE_PATH RECURSIVE_REQUIRES_CLONE NAMESPACE_NSFS_ROOT_RECURSIVE"),
    "fsmount": ("raw-differential", "pass", "SCALARS_BEFORE_DESCRIPTOR UNCREATED_CONTEXT_EINVAL TMPFS_CLONE_CLOEXEC DETACHED_DIRECTORY_PATH_ONLY_LOOKUP NAMESPACE_NSFS_EMPTY_TMPFS_ROOT"),
    "open-tree-attr": ("raw-differential", "pass", "CLONE_CLOEXEC_DIRECTORY READONLY_CLONE_SOURCE_UNCHANGED VALIDATION_ORDER NAMESPACE_NOOP_AND_NONMOUNT_ATTR"),
})

CONTRACTS["userns-root"] = (
    "raw-differential", "pass", "CLONE_AND_UNSHARE_CHROOT_EPERM",
)
PROGRAM_CASES["task-control"] += ("userns-root",)

# Include the real user-namespace create/creator-retention probe.
_fsconfig = CONTRACTS["fsconfig"]
CONTRACTS["fsconfig"] = (_fsconfig[0], _fsconfig[1], _fsconfig[2] + " USERNS_CREATE_AND_PINNED_OWNER")

_pivot = CONTRACTS["pivot-root"]
CONTRACTS["pivot-root"] = (_pivot[0], _pivot[1], _pivot[2] + " INHERITED_PLACEMENT_LOCK_TRANSFER")

# The registry is static: the gate reads it to decide whether a claimed
# syscall names a program this runner really executes.
PROGRAMS = tuple(PROGRAM_CASES)

# This explicitly selected profile is not part of default ABI coverage. In
# particular, the default rseq program still requires the disabled behavior.
RSEQ_SLICE_PROGRAM = "rseq-slice"
RSEQ_SLICE_CASE = "rseq_slice_yield"
RSEQ_SLICE_CONTRACT = (
    "enabled-differential", "pass",
    "V2_REGISTRATION_AND_PRCTL IRQ_GRANT_YIELDS IRQ_GRANT_EXPIRES_WITHOUT_SYSCALL "
    "UNRELATED_SYSCALL_REVOKES UNREGISTER_CLEARS_OPT_IN",
)
RSEQ_SLICE_SUCCESS = "THEKERNEL_RSEQ_SLICE_DIFFERENTIAL_OK"


def program_cases(program: str) -> tuple[str, ...]:
    return (RSEQ_SLICE_CASE,) if program == RSEQ_SLICE_PROGRAM else PROGRAM_CASES[program]


SHSTK_REJECTION = "THEKERNEL_SHADOW_STACK_REJECTION_OK"


def _contract(case: str, no_shstk: bool = False) -> tuple[str, str, str]:
    if no_shstk and case == "map_shadow_stack":
        return "no-shstk", "pass", "CPUID_ABSENT_EOPNOTSUPP"
    return RSEQ_SLICE_CONTRACT if case == RSEQ_SLICE_CASE else CONTRACTS[case]


def _program_success(program: str) -> str:
    return RSEQ_SLICE_SUCCESS if program == RSEQ_SLICE_PROGRAM else PROGRAM_SUCCESS[program]


def selected_programs(*, rseq_slice_extension: bool = False) -> tuple[str, ...]:
    """The guest programs the current run exercises.

    ``THEKERNEL_ABI_PROGRAMS`` narrows the set to a comma-separated list so a
    single failing program can be reproduced without paying for a boot that
    runs every other one first.  The comparison stays meaningful because both
    guests run the same narrowed list and every assertion of every selected
    program is still required.  Unset means every registered program, which is
    what the gate always sees because it does not run a guest.
    The enabled rseq slice lane has a fixed, separate program selection.
    """
    requested = os.environ.get("THEKERNEL_ABI_PROGRAMS")
    if rseq_slice_extension:
        if requested is not None:
            raise RunnerError("enabled rseq slice ABI lane does not accept THEKERNEL_ABI_PROGRAMS")
        return (RSEQ_SLICE_PROGRAM,)
    if requested is None:
        return PROGRAMS
    selected = tuple(name.strip() for name in requested.split(",") if name.strip())
    unknown = [name for name in selected if name not in PROGRAM_CASES]
    if unknown or not selected:
        raise RunnerError(
            "THEKERNEL_ABI_PROGRAMS must name registered programs; "
            f"unknown={unknown or requested!r}"
        )
    return selected
PROGRAM_SUCCESS = {
    "errno-priority": "THEKERNEL_ERRNO_PRIORITY_OK",
    "sysfs-catalog": "THEKERNEL_SYSFS_CATALOG_DIFFERENTIAL_OK",
    "kexec-file-admission": "THEKERNEL_KEXEC_FILE_ADMISSION_DIFFERENTIAL_OK",
    "shadow-stack": "THEKERNEL_SHADOW_STACK_DIFFERENTIAL_OK",
    "security-boundary": "THEKERNEL_SECURITY_BOUNDARY_DIFFERENTIAL_OK",
    "mm-lifecycle": "THEKERNEL_MM_LIFECYCLE_DIFFERENTIAL_OK",
    "task-admission": "THEKERNEL_TASK_ADMISSION_DIFFERENTIAL_OK",
    "robust-list": "THEKERNEL_ROBUST_LIST_DIFFERENTIAL_OK",
    "io-mpx": "THEKERNEL_IO_MPX_DIFFERENTIAL_OK",
    "stat-family": "THEKERNEL_STAT_FAMILY_OK",
    "listns": "THEKERNEL_LISTNS_DIFFERENTIAL_OK",
    "ptrace-threads": "THEKERNEL_PTRACE_THREADS_OK",
    "ptrace-exit": "THEKERNEL_PTRACE_EXIT_HANDOFF_OK",
    "ptrace-listen": "THEKERNEL_PTRACE_LISTEN_OK",
    "ptrace-syscall": "THEKERNEL_PTRACE_SYSCALL_OK",
    "ptrace-step": "THEKERNEL_PTRACE_STEP_OK",
    "ptrace-stop-ready": "THEKERNEL_PTRACE_STOP_READY_OK",
    "ptrace-fork": "THEKERNEL_PTRACE_FORK_OK",
    "ptrace-exec": "THEKERNEL_PTRACE_EXEC_OK",
    "ptrace-breakpoint": "THEKERNEL_PTRACE_BREAKPOINT_OK",
    "ptrace-registers": "THEKERNEL_PTRACE_REGISTERS_DIFFERENTIAL_OK",
    "tty-job-control": "THEKERNEL_TTY_JOB_CONTROL_OK",
    "tty-termios": "THEKERNEL_TTY_TERMIOS_OK",
    "unix-write-credentials": "THEKERNEL_UNIX_WRITE_CREDENTIALS_OK",
    "scheduler-basic": "THEKERNEL_SCHEDULER_BASIC_DIFFERENTIAL_OK",
    "fs-boundary": "THEKERNEL_FS_BOUNDARY_PASS",
    "stat-access": "THEKERNEL_STAT_ACCESS_OK",
    "eventfd": "THEKERNEL_EVENTFD_OK", "creat": "THEKERNEL_CREAT_OK",
    "time": "THEKERNEL_TIME_OK", "umask": "THEKERNEL_UMASK_OK",
    "identity": "THEKERNEL_IDENTITY_OK",
    "native-ni": "THEKERNEL_NATIVE_NI_OK", "fsattrs": "THEKERNEL_FSATTRS_OK",
    "mm-contracts": "THEKERNEL_MM_CONTRACTS_OK", "network-basic": "THEKERNEL_NETWORK_BASIC_PASS",
    "signal-boundary": "THEKERNEL_SIGNAL_BOUNDARY_PASS",
    "socket-msg": "THEKERNEL_SOCKET_MSG_OK",
    "task-control": "THEKERNEL_TASK_CONTROL_OK",
    "fs-abi": "THEKERNEL_FS_ABI_OK",
    "epoll-membarrier": "THEKERNEL_EPOLL_MEMBARRIER_OK",
    "socket-provider": "THEKERNEL_SOCKET_PROVIDER_PASS",
    "lsm-abi": "THEKERNEL_LSM_ABI_OK",
    "time-abi": "THEKERNEL_TIME_ABI_OK",
    "wait-abi": "THEKERNEL_WAIT_ABI_DIFFERENTIAL_OK",
    "mount-api": "THEKERNEL_MOUNT_API_OK",
    "keyring-random": "THEKERNEL_KEYRING_RANDOM_OK",
    "landlock-abi": "THEKERNEL_LANDLOCK_ABI_OK",
    "futex-abi": "THEKERNEL_FUTEX_ABI_DIFFERENTIAL_OK",
    "sysadmin-abi": "THEKERNEL_SYSADMIN_ABI_OK",
    "sysv-ipc": "THEKERNEL_SYSVIPC_OK",
    "posix-mqueue": "THEKERNEL_POSIX_MQUEUE_OK",
    "console-integrity": "THEKERNEL_CONSOLE_INTEGRITY_OK",
    "clock-abi": "THEKERNEL_CLOCK_ABI_DIFFERENTIAL_OK",
    "aio": "THEKERNEL_AIO_OK",
    "rseq": "THEKERNEL_RSEQ_DIFFERENTIAL_OK",
    "fd-lifecycle": "THEKERNEL_FD_LIFECYCLE_OK",
    "memfd-create": "THEKERNEL_MEMFD_CREATE_OK",
    "io-uring-register": "THEKERNEL_IO_URING_REGISTER_OK",
    "io-uring-register-opcodes": "THEKERNEL_IO_URING_REGISTER_OPCODES_OK",
    "io-uring-setup-batch": "THEKERNEL_IO_URING_SETUP_BATCH_OK",
}
PROGRAM_COMPLETIONS = tuple(PROGRAM_SUCCESS.values())

# A test file existing is insufficient: a claimed syscall must name a case
# that this runner actually requires from the registered guest program.
SYSCALL_CASES = {
    139: ("sysfs-catalog", "sysfs"), 320: ("kexec-file-admission", "kexec_file_load"),
    453: ("shadow-stack", "map_shadow_stack"),
    317: ("security-boundary", "seccomp"), 323: ("security-boundary", "userfaultfd"),
    321: ("security-boundary", "bpf"), 298: ("security-boundary", "perf_event_open"),
    25: ("mm-lifecycle", "mremap"), 216: ("mm-lifecycle", "remap_file_pages"),
    152: ("mm-lifecycle", "munlockall"), 447: ("mm-lifecycle", "memfd_secret"),
    330: ("mm-lifecycle", "pkey_alloc"), 329: ("mm-lifecycle", "pkey_mprotect"),
    331: ("mm-lifecycle", "pkey_free"),
    24: ("task-admission", "sched_yield"), 312: ("task-admission", "kcmp"),
    335: ("task-admission", "uretprobe"), 336: ("task-admission", "uprobe"),
    163: ("task-admission", "acct"), 153: ("task-admission", "vhangup"),
    161: ("task-admission", "chroot"),
    273: ("robust-list", "set_robust_list"), 274: ("robust-list", "get_robust_list"),
    60: ("robust-list", "exit"), 245: ("posix-mqueue", "mq_getsetattr"),
    # These existing programs assert the syscall's observable result, not just
    # incidental setup: ptrace child return/exit status, replaced exec image,
    # SQ consumption/CQEs, and final detached SHM destruction respectively.
    56: ("ptrace-fork", "ptrace-fork"), 57: ("ptrace-fork", "ptrace-fork"),
    58: ("ptrace-fork", "ptrace-fork"),
    59: ("ptrace-exec", "ptrace-exec"), 322: ("memfd-create", "memfd-create"),
    426: ("io-uring-setup-batch", "io-uring-setup-batch"),
    67: ("sysv-ipc", "sysvipc-shm-dest"),
    7: ("io-mpx", "poll"), 23: ("io-mpx", "select"),
    270: ("io-mpx", "pselect6"), 271: ("io-mpx", "ppoll"),
    213: ("io-mpx", "epoll_create"), 291: ("io-mpx", "epoll_create1"),
    232: ("io-mpx", "epoll_wait"), 281: ("io-mpx", "epoll_pwait"),
    441: ("io-mpx", "epoll_pwait2"),
    4: ("stat-family", "stat"), 5: ("stat-family", "fstat"), 6: ("stat-family", "lstat"),
    137: ("stat-family", "statfs"), 138: ("stat-family", "fstatfs"),
    470: ("listns", "listns"),
    # Only the disabled-config ENOSYS of 471 is asserted by this program.
    471: ("rseq", "rseq"),
    204: ("scheduler-basic", "sched_getaffinity"),
    203: ("scheduler-basic", "sched_setaffinity"),
    309: ("scheduler-basic", "getcpu"),
    142: ("scheduler-basic", "sched_setparam"),
    144: ("scheduler-basic", "sched_setscheduler"),
    146: ("scheduler-basic", "sched_get_priority_max"),
    147: ("scheduler-basic", "sched_get_priority_min"),

    254: ("fs-boundary", "inotify_add_watch"), 289: ("fs-boundary", "signalfd4"),
    253: ("fs-boundary", "inotify_init"), 294: ("fs-boundary", "inotify_init1"),
    255: ("fs-boundary", "inotify_rm_watch"), 282: ("fs-boundary", "signalfd"),
    132: ("fs-boundary", "utime"), 235: ("fs-boundary", "utimes"),
    261: ("fs-boundary", "futimesat"), 452: ("fs-boundary", "fchmodat2"),
    277: ("fs-boundary", "sync_file_range"), 451: ("fs-boundary", "cachestat"),
    162: ("fs-boundary", "sync"),
    333: ("aio", "io_pgetevents"), 334: ("rseq", "rseq"),
    436: ("fd-lifecycle", "close-range"), 437: ("fd-lifecycle", "openat2"),
    303: ("fd-lifecycle", "name-to-handle-at"), 304: ("fd-lifecycle", "open-by-handle-at"),
    434: ("fd-lifecycle", "pidfd-open"), 438: ("fd-lifecycle", "pidfd-getfd"),
    286: ("fs-boundary", "timerfd_settime"), 149: ("mm-contracts", "mlock"),
    325: ("mm-contracts", "mlock2"), 150: ("mm-contracts", "munlock"),
    440: ("mm-contracts", "process-madvise"), 151: ("mm-contracts", "mlockall"),
    448: ("mm-contracts", "process-mrelease"), 12: ("mm-contracts", "brk"),
    9: ("mm-contracts", "mmap"), 28: ("mm-contracts", "madvise"),
    26: ("mm-contracts", "msync"),
    73: ("fs-boundary", "flock"), 280: ("fs-boundary", "utimensat"),
    285: ("fs-boundary", "fallocate"), 187: ("fs-boundary", "readahead"),
    21: ("stat-access", "access"), 269: ("stat-access", "faccessat"),
    439: ("stat-access", "faccessat2"), 262: ("stat-access", "newfstatat"),
    332: ("stat-access", "statx"),
    297: ("signal-boundary", "rt_tgsigqueueinfo"),
    13: ("signal-boundary", "rt_sigaction"), 131: ("signal-boundary", "sigaltstack"),
    85: ("creat", "creat"), 95: ("umask", "umask"), 201: ("time", "time"),
    63: ("fs-abi", "uname"), 99: ("fs-abi", "sysinfo"),
    111: ("identity", "identity-pgid"),
    295: ("fs-abi", "vector-io"), 296: ("fs-abi", "vector-io"), 326: ("fs-abi", "vector-io"),
    173: ("task-control", "ioperm"),
    256: ("mm-contracts", "migrate-pages"), 450: ("mm-contracts", "set-mempolicy-home-node"),
    429: ("mount-api", "mount-descriptors"),
    430: ("mount-api", "mount-descriptors"),
    442: ("mount-api", "mount-descriptors"),
    458: ("mount-api", "mount-descriptors"),
    14: ("signal-boundary", "rt_sigprocmask"),
    15: ("signal-boundary", "rt_sigreturn"),
    34: ("signal-boundary", "pause"),
    39: ("wait-abi", "getpid"),
    62: ("signal-boundary", "kill"),
    110: ("wait-abi", "getppid"),
    127: ("signal-boundary", "rt_sigpending"),
    128: ("signal-boundary", "rt_sigtimedwait"),
    129: ("signal-boundary", "rt_sigqueueinfo"),
    130: ("signal-boundary", "rt_sigsuspend"),
    186: ("wait-abi", "gettid"),
    200: ("signal-boundary", "tkill"),
    218: ("wait-abi", "set_tid_address"),
    234: ("signal-boundary", "tgkill"), 319: ("memfd-create", "memfd-create"), 121: ("identity", "identity-pgid"), 112: ("identity", "identity-pgid"), 124: ("identity", "identity-pgid"),
    113: ("identity", "identity-setres"), 114: ("identity", "identity-setres"), 117: ("identity", "identity-setres"), 119: ("identity", "identity-setres"),
    125: ("identity", "identity-capget"),
    68: ("sysv-ipc", "sysvipc-limits"), 456: ("futex-abi", "futex-abi-requeue-pi-plain"), 64: ("sysv-ipc", "sysvipc-semget-bounds"), 70: ("sysv-ipc", "sysvipc-task-pid"), 30: ("sysv-ipc", "sysvipc-shmat-range"),
    102: ("identity", "identity-ids"),
    107: ("identity", "identity-ids"),
    104: ("identity", "identity-ids"),
    108: ("identity", "identity-ids"),
    118: ("identity", "identity-ids"),
    120: ("identity", "identity-ids"),
    105: ("identity", "identity-switch"),
    106: ("identity", "identity-switch"),
    115: ("identity", "identity-groups"),
    116: ("identity", "identity-groups"),
    122: ("identity", "identity-fsids"),
    123: ("identity", "identity-fsids"),
    97: ("identity", "identity-limits"),
    160: ("identity", "identity-limits"),
    302: ("identity", "identity-limits"),
    98: ("identity", "identity-usage"),
    135: ("identity", "identity-personality"),
    170: ("identity", "identity-uts"),
    171: ("identity", "identity-uts"),
    0: ("fs-abi", "fs-basic"),
    35: ("time-abi", "time-timer"),
    36: ("time-abi", "time-timer"),
    37: ("time-abi", "time-timer"),
    38: ("time-abi", "time-timer"),
    100: ("time-abi", "time-timer"),
    223: ("time-abi", "time-timer"),
    224: ("time-abi", "time-timer"),
    226: ("time-abi", "time-timer"),
    283: ("time-abi", "time-timer"),
    287: ("time-abi", "time-timer"),
    2: ("fs-abi", "fs-path"),
    22: ("fs-abi", "fs-path"),
    78: ("fs-abi", "fs-path"),
    80: ("fs-abi", "fs-path"),
    81: ("fs-abi", "fs-path"),
    82: ("fs-abi", "fs-path"),
    83: ("fs-abi", "fs-path"),
    84: ("fs-abi", "fs-path"),
    86: ("fs-abi", "fs-path"),
    87: ("fs-abi", "fs-path"),
    88: ("fs-abi", "fs-path"),
    89: ("fs-abi", "fs-path"),
    90: ("fs-abi", "fs-path"),
    91: ("fs-abi", "fs-path"),
    92: ("fs-abi", "fs-path"),
    93: ("fs-abi", "fs-path"),
    94: ("fs-abi", "fs-path"),
    133: ("fs-abi", "fs-path"),
    258: ("fs-abi", "fs-path"),
    259: ("fs-abi", "fs-path"),
    260: ("fs-abi", "fs-path"),
    263: ("fs-abi", "fs-path"),
    264: ("fs-abi", "fs-path"),
    265: ("fs-abi", "fs-path"),
    266: ("fs-abi", "fs-path"),
    267: ("fs-abi", "fs-path"),
    268: ("fs-abi", "fs-path"),
    316: ("fs-abi", "fs-path"),
    1: ("fs-abi", "fs-basic"),
    3: ("fs-abi", "fs-basic"),
    8: ("fs-abi", "fs-basic"),
    17: ("fs-abi", "fs-basic"),
    18: ("fs-abi", "fs-basic"),
    19: ("fs-abi", "fs-basic"),
    20: ("fs-abi", "fs-basic"),
    32: ("fs-abi", "fs-basic"),
    33: ("fs-abi", "fs-basic"),
    74: ("fs-abi", "fs-basic"),
    75: ("fs-abi", "fs-basic"),
    76: ("fs-abi", "fs-basic"),
    77: ("fs-abi", "fs-basic"),
    217: ("fs-abi", "fs-basic"),
    221: ("fs-abi", "fs-basic"),
    257: ("fs-abi", "fs-basic"),
    292: ("fs-abi", "fs-basic"),
    136: ("fs-abi", "ustat"),
    284: ("eventfd", "eventfd"), 290: ("eventfd", "eventfd"),
    463: ("fsattrs", "setxattrat"), 464: ("fsattrs", "getxattrat"),
    465: ("fsattrs", "listxattrat"), 466: ("fsattrs", "removexattrat"),
    467: ("fsattrs", "open-tree-attr"), 468: ("fsattrs", "file-getattr"),
    469: ("fsattrs", "file-setattr"),
    188: ("fsattrs", "xattr-classic"),
    189: ("fsattrs", "xattr-classic"),
    190: ("fsattrs", "xattr-classic"),
    191: ("fsattrs", "xattr-classic"),
    192: ("fsattrs", "xattr-classic"),
    193: ("fsattrs", "xattr-classic"),
    194: ("fsattrs", "xattr-classic"),
    195: ("fsattrs", "xattr-classic"),
    196: ("fsattrs", "xattr-classic"),
    197: ("fsattrs", "xattr-classic"),
    198: ("fsattrs", "xattr-classic"),
    199: ("fsattrs", "xattr-classic"),
    10: ("mm-contracts", "mprotect"), 11: ("mm-contracts", "munmap"),
    27: ("mm-contracts", "mincore"), 310: ("mm-contracts", "process-vm-readv"),
    311: ("mm-contracts", "process-vm-writev"), 462: ("mm-contracts", "mseal"),
    # Message-transfer flags, byte-stream MSG_WAITALL and recvmmsg deadlines.
    44: ("socket-msg", "socket_msg.send_flags"),
    45: ("socket-msg", "socket_msg.send_flags"),
    47: ("socket-msg", "socket_msg.waitall_stream"),
    46: ("socket-msg", "socket_msg.send_flags"),
    307: ("socket-msg", "socket_msg.sendmmsg_flags"),
    299: ("socket-msg", "socket_msg.recvmmsg_deadline"),
    # prctl and the task-control syscalls it fronts.
    157: ("task-control", "prctl-name"), 158: ("task-control", "arch_prctl"),
    109: ("task-control", "setpgid"), 126: ("task-control", "capset"),
    154: ("task-control", "modify_ldt"), 172: ("task-control", "iopl"),
    279: ("task-control", "move_pages"), 435: ("task-control", "clone3"),
    233: ("epoll-membarrier", "epoll-membarrier"), 324: ("epoll-membarrier", "epoll-membarrier"),
    219: ("epoll-membarrier", "epoll-membarrier"),
    # Filesystem and descriptor boundary rules.
    16: ("fs-abi", "ioctl"), 72: ("fs-abi", "fcntl"), 79: ("fs-abi", "getcwd"),
    103: ("fs-abi", "syslog"), 165: ("fs-abi", "mount"), 166: ("fs-abi", "umount2"),
    169: ("fs-abi", "reboot"), 276: ("fs-abi", "tee"), 278: ("fs-abi", "vmsplice"),
    275: ("fs-abi", "splice"), 276: ("fs-abi", "tee"), 278: ("fs-abi", "vmsplice"),
    293: ("fs-abi", "pipe2"), 306: ("fs-abi", "syncfs"), 424: ("fs-abi", "pidfd-send-signal"),
    327: ("fs-abi", "preadv2"), 328: ("fs-abi", "pwritev2"),
    # Socket provider creation, address length and option-table rules.
    41: ("socket-provider", "socket_creation_order"),
    53: ("socket-provider", "socket_null_operations"),
    49: ("socket-provider", "socket_address_lengths"),
    54: ("socket-provider", "socket_sol_socket_table"),
    55: ("socket-provider", "socket_netlink_option_table"),
    42: ("socket-provider", "socket_netlink_policy"),
    51: ("socket-provider", "socket_name_record"),
    52: ("socket-provider", "socket_name_record"),
    43: ("socket-provider", "socket_null_operations"),
    288: ("socket-provider", "socket_null_operations"),
    48: ("socket-provider", "socket_null_operations"),
    50: ("socket-provider", "socket_null_operations"),
    # LSM attribute syscalls.
    461: ("lsm-abi", "lsm-self-attr"), 459: ("lsm-abi", "lsm-self-attr"),
    460: ("lsm-abi", "lsm-self-attr"),
    # Clocks, timers and the timex state machine.
    96: ("time-abi", "gettimeofday"), 164: ("time-abi", "settimeofday"),
    159: ("time-abi", "adjtimex"), 305: ("time-abi", "clock_adjtime"),
    222: ("time-abi", "timer_create"), 225: ("time-abi", "timer_getoverrun"),
    227: ("time-abi", "clock_settime"), 229: ("time-abi", "clock_getres"),
    230: ("time-abi", "clock_nanosleep"), 228: ("time-abi", "gettimeofday"),
    # Child reaping, scheduler attributes and the memory policy ABI.
    61: ("wait-abi", "wait4"), 247: ("wait-abi", "waitid"),
    314: ("wait-abi", "sched_attr"), 315: ("wait-abi", "sched_attr"),
    140: ("wait-abi", "getpriority"), 141: ("wait-abi", "setpriority"),
    231: ("wait-abi", "exit_group"),
    143: ("wait-abi", "sched_query"), 145: ("wait-abi", "sched_query"),
    251: ("wait-abi", "ioprio"),
    252: ("wait-abi", "ioprio"), 101: ("wait-abi", "ptrace_stop"),
    40: ("wait-abi", "sched_rr_get_interval"), 148: ("wait-abi", "sched_rr_get_interval"),
    449: ("futex-abi", "futex-abi-waitv-numa"),
    206: ("aio", "aio"), 207: ("aio", "aio"), 208: ("aio", "aio"),
    209: ("aio", "aio"), 210: ("aio", "aio"),
    425: ("io-uring-register", "io-uring-register"),
    427: ("io-uring-register", "io-uring-register"),
    237: ("wait-abi", "mempolicy"), 238: ("wait-abi", "mempolicy"),
    239: ("wait-abi", "mempolicy"),
    # Mount API, quota and fanotify validation order.
    428: ("mount-api", "open-tree"), 431: ("mount-api", "fsconfig"),
    432: ("mount-api", "fsmount"), 433: ("mount-api", "fspick"),
    457: ("mount-api", "statmount"), 179: ("mount-api", "quotactl"),
    443: ("mount-api", "quotactl-fd"), 155: ("mount-api", "pivot-root"),
    300: ("mount-api", "fanotify-init"), 301: ("mount-api", "fanotify-mark"),
    # Randomness, keyrings and the Landlock ABI10 surface.
    318: ("keyring-random", "keyring-random"), 248: ("keyring-random", "keyring-random"),
    249: ("keyring-random", "keyring-random"), 250: ("keyring-random", "keyring-random"),
    444: ("landlock-abi", "landlock-create"), 445: ("landlock-abi", "landlock-add-rule"),
    446: ("landlock-abi", "landlock-restrict-self"),
    # Priority inheritance, requeue and the futex2 NUMA extension.
    202: ("futex-abi", "futex-abi-opcode"),
    454: ("futex-abi", "futex-abi-futex2-flags"), 455: ("futex-abi", "futex-abi-futex2-flags"),
    # System administration, module images and the ptrace request table.
    101: ("sysadmin-abi", "sysadmin-abi.ptrace-requests"),
    272: ("sysadmin-abi", "sysadmin-abi.unshare-flags"),
    167: ("sysadmin-abi", "sysadmin-abi.swap-flags"),
    168: ("sysadmin-abi", "sysadmin-abi.swap-flags"),
    175: ("sysadmin-abi", "sysadmin-abi.module-image"),
    313: ("sysadmin-abi", "sysadmin-abi.module-image"),
    176: ("sysadmin-abi", "sysadmin-abi.module-image"),
    246: ("sysadmin-abi", "sysadmin-abi.kexec-load"),
    # System V IPC identity, index semantics and errno order.
    68: ("sysv-ipc", "sysvipc-ids"), 71: ("sysv-ipc", "sysvipc-ids"),
    64: ("sysv-ipc", "sysvipc-sem"), 65: ("sysv-ipc", "sysvipc-sem"),
    66: ("sysv-ipc", "sysvipc-sem"), 220: ("sysv-ipc", "sysvipc-errno"),
    69: ("sysv-ipc", "sysvipc-errno"), 70: ("sysv-ipc", "sysvipc-errno"),
    29: ("sysv-ipc", "sysvipc-shm-lock"), 30: ("sysv-ipc", "sysvipc-shm-dest"),
    31: ("sysv-ipc", "sysvipc-shm-dest"),
    # POSIX message queues.
    240: ("posix-mqueue", "mq_open"), 241: ("posix-mqueue", "mq_unlink"),
    242: ("posix-mqueue", "mq_timedsend"), 243: ("posix-mqueue", "mq_timedreceive"),
    244: ("posix-mqueue", "mq_notify"),
}
SYSCALL_CASES[308] = ("task-control", "setns")



@dataclass(frozen=True)
class AbiConfig:
    targets: tuple[BenchmarkTarget, ...]
    rootfs: Path
    workdir: Path
    cpus: int = 4
    memory: str = "4G"
    timeout: float = 1800.0
    rseq_slice_extension: bool = False
    hosted: bool = False


def registered_priority_labels() -> set[str]:
    """Return qualified case/marker identities; a shared marker alone is not coverage."""
    return {f"{case.removeprefix('priority-')}:{marker}" for case in PROGRAM_CASES["errno-priority"]
            for marker in CONTRACTS[case][2].split()}


def expected_records(programs: tuple[str, ...] | None = None, *, no_shstk: bool = False) -> list[str]:
    wanted = {case for name in (PROGRAMS if programs is None else programs) for case in program_cases(name)}
    records = []
    for name in (*CONTRACTS, RSEQ_SLICE_CASE):
        if name not in wanted:
            continue
        suffix, outcome, assertions = _contract(name, no_shstk)
        case = f"{name}.{suffix}"
        records.append(f"THEKERNEL_ABI_CASE {case}")
        records.extend(f"THEKERNEL_ABI_ASSERT {case} {assertion} {outcome}" for assertion in assertions.split())
        records.append(f"THEKERNEL_ABI_RESULT {case} {outcome}")
    return records


def parse_abi_log(path: Path, *, linux: bool = False, programs: tuple[str, ...] | None = None,
                  hosted: bool = False) -> Counter:
    text = path.read_text(encoding="utf-8", errors="replace")
    lines = text.splitlines()
    if programs is None:
        programs = PROGRAMS
    # Only the hosted profile may attest rejection on a CPU without SHSTK.
    # Both guests must produce the same contract; exit 77 is never a pass.
    no_shstk = SHSTK_REJECTION in lines
    if no_shstk and (not hosted or "shadow-stack" not in programs
                     or _program_success("shadow-stack") in lines):
        raise RunnerError(f"unexpected shadow stack rejection: {path}")
    completions = tuple(SHSTK_REJECTION if no_shstk and name == "shadow-stack"
                        else _program_success(name) for name in programs)
    failed = [line for line in lines
              if line.startswith("# THEKERNEL_TEST_END ") and not line.endswith(" result=0")]
    if failed:
        raise RunnerError(f"ABI guest failures: {', '.join(failed)}; log={path}")
    if lines.count(COMPLETE_MARKER) != 1:
        raise RunnerError(f"ABI guest did not complete exactly once: {path}")
    if any(lines.count(marker) != 1 for marker in completions):
        raise RunnerError(f"ABI program completion is missing or duplicated: {path}")
    if any(lines.index(marker) > lines.index(COMPLETE_MARKER) for marker in completions):
        raise RunnerError(f"ABI aggregate completion precedes a program completion: {path}")
    if re.search(r"^THEKERNEL_\S*(?:FAIL|SKIP)(?:\s|$)", text, re.MULTILINE):
        raise RunnerError(f"ABI guest reported a failure or skip: {path}")
    intervals = [line for line in lines if line.startswith("# THEKERNEL_TEST_")]
    if len(intervals) != 2 * len(programs):
        raise RunnerError(f"ABI watchdog intervals are missing or duplicated: {path}")
    owned_record_count = 0
    for index, name in enumerate(programs, 1):
        begin = rf"# THEKERNEL_TEST_BEGIN {index} abi-{re.escape(name)} timeout_seconds=[1-9][0-9]*"
        end = f"# THEKERNEL_TEST_END {index} abi-{name} result=0"
        if not re.fullmatch(begin, intervals[2 * (index - 1)]) or intervals[2 * index - 1] != end:
            raise RunnerError(f"ABI program lacks a unique successful watchdog interval: {name}: {path}")
        first, last = lines.index(intervals[2 * (index - 1)]), lines.index(end)
        if last >= lines.index(COMPLETE_MARKER):
            raise RunnerError(f"ABI watchdog interval outlives aggregate completion: {path}")
        expected_case_names = {f"{case}.{_contract(case, no_shstk)[0]}" for case in program_cases(name)}
        owned = [line for line in lines[first + 1:last] if line.startswith("THEKERNEL_ABI_")]
        owned_record_count += len(owned)
        if (not owned or any(len(line.split()) < 2 or line.split()[1] not in expected_case_names for line in owned)
                or completions[index - 1] not in lines[first + 1:last]):
            raise RunnerError(f"ABI program records do not belong to its watchdog interval: {name}: {path}")
    if linux:
        validate_linux_boot(text, path)
        cmdlines = re.findall(r"^(?:\[\s*\d+\.\d+\]\s+)?Kernel command line: (.+)$", text, re.M)
        if len(cmdlines) != 1 or "no5lvl" not in cmdlines[0].split():
            raise RunnerError(f"ABI oracle requires four-level paging (no5lvl); rebuild the Linux ESP: {path}")
    ordered = [line for line in lines if line.startswith("THEKERNEL_ABI_")]
    if owned_record_count != len(ordered) - 1:
        raise RunnerError(f"ABI case records escaped their program watchdog interval: {path}")
    records = Counter(ordered)
    expected = Counter(expected_records(programs, no_shstk=no_shstk) + [COMPLETE_MARKER])
    if records != expected:
        raise RunnerError(f"ABI assertions missing, duplicated or unexpected: {path}; missing={list((expected - records).elements())}; unexpected={list((records - expected).elements())}")
    active = None
    for record in ordered[:-1]:
        fields = record.split()
        if fields[0] == "THEKERNEL_ABI_CASE" and active is None:
            active = fields[1]
        elif fields[0] == "THEKERNEL_ABI_ASSERT" and fields[1] == active:
            pass
        elif fields[0] == "THEKERNEL_ABI_RESULT" and fields[1] == active:
            active = None
        else:
            raise RunnerError(f"ABI record is outside its active case: {path}: {record}")
    if active is not None or ordered[-1] != COMPLETE_MARKER:
        raise RunnerError(f"ABI completion precedes finished cases: {path}")
    return records


def run_abi_differential(config: AbiConfig) -> Path:
    if sorted(target.name for target in config.targets) != ["baseline", "linux"]:
        raise RunnerError("ABI differential requires exactly baseline and linux targets")
    if config.cpus not in (1, 4) or not math.isfinite(config.timeout) or config.timeout <= 0:
        raise RunnerError("ABI differential requires 1/4 vCPUs and a positive timeout")
    validate_storage(config.workdir)
    for path in (config.rootfs, *(p for target in config.targets for p in (target.kernel, target.esp))):
        if not path.is_file() or not path.stat().st_size:
            raise RunnerError(f"ABI input is missing or empty: {path}")
    programs = selected_programs(rseq_slice_extension=config.rseq_slice_extension)
    priority_expected = None
    if "errno-priority" in programs:
        from tools.ci.errno_priority import load_expected_errnos
        try:
            priority_expected = load_expected_errnos()
        except (OSError, ValueError) as error:
            raise RunnerError(f"cannot read errno model: {error}") from error
        if priority_expected.keys() != registered_priority_labels():
            raise RunnerError("errno model observations differ from the independent ABI registry")
    config.workdir.mkdir(parents=True, exist_ok=True)
    prefix = "abi-rseq-slice-" if config.rseq_slice_extension else "abi-"
    directory = Path(tempfile.mkdtemp(prefix=prefix, dir=config.workdir))
    base = directory / "rootfs-base.img"
    observations = []
    failures = []
    clean_logs = {}
    boot_copies = []
    try:
        targets = []
        for target in config.targets:
            current = directory / target.name
            current.mkdir()
            kernel, esp = current / "kernel", current / "boot.esp"
            boot_copies.extend((kernel, esp))
            shutil.copyfile(target.kernel, kernel)
            shutil.copyfile(target.esp, esp)
            validate = validate_linux_esp_kernel if target.name == "linux" else validate_thekernel_esp_kernel
            validate(kernel, esp)
            targets.append(BenchmarkTarget(target.name, kernel, esp))
        shutil.copyfile(config.rootfs, base)
        for target in targets:
            current = directory / target.name
            rootfs = current / "rootfs.img"
            commands = current / "commands"
            workloads = []
            case_timeout = min(120, max(1, math.ceil(config.timeout)))
            for index, name in enumerate(programs, 1):
                command = f"/opt/thekernel-tests/portable/{name}-differential"
                if config.hosted and name == "shadow-stack":
                    command += " --hosted"
                if name == "unix-write-credentials":
                    command += " --require-id-change"
                workloads.extend((
                    f'echo "# THEKERNEL_TEST_BEGIN {index} abi-{name} timeout_seconds={case_timeout}"',
                    f"{command}; result=$?",
                    '[ "$result" = 0 ] || failed=1',
                    f'echo "# THEKERNEL_TEST_END {index} abi-{name} result=$result"',
                ))
            setup = "failed=0\n"
            if target.name == "linux":
                # Linux DEBUG_STACK_USAGE informational printk output can split
                # userspace assertion lines on the serial console. Keep errors
                # visible and retain the already emitted boot version banner.
                setup += "echo 3 > /proc/sys/kernel/printk || failed=1\n"
            if target.name == "linux" and not config.rseq_slice_extension:
                # The shell init has no network service. UDP error-queue
                # contracts require the same usable loopback as TheKernel.
                setup += "ip link set lo up || failed=1\n"
                # The shell init does not mount devpts, unlike TheKernel's
                # pseudofs. Unix98 PTY contracts need /dev/pts on both sides.
                setup += "mkdir -p /dev/pts && mount -t devpts devpts /dev/pts || failed=1\n"
            commands.write_text(
                setup + "\n".join(workloads) + "\n" +
                f'[ "$failed" = 0 ] && echo {COMPLETE_MARKER}\n'
                "/bin/busybox poweroff -f\nexit\n", encoding="utf-8")
            try:
                shutil.copyfile(base, rootfs)
                with rootfs.open("r+b") as image:
                    os.fsync(image.fileno())
                result = run(RunConfig(
                    arch="x86_64", kernel=target.kernel, esp=target.esp,
                    rootfs=rootfs, rootfs_transport="drive", rootfs_mode="rw",
                    workdir=current, log_path=current / "console.log", input_path=commands,
                    limits=RunLimits(total_timeout_secs=config.timeout),
                    interaction=Interaction(interactive=True, input_after_marker=SHELL_MARKER,
                                            input_line_after_marker=SHELL_MARKER),
                    memory=config.memory, cpus=config.cpus, accel="kvm", graphics_profile="headless",
                ))
                if (not result.guest_clean_shutdown or result.error_message is not None
                        or result.runner_termination_reason is not None):
                    detail = result.error_message or result.runner_termination_reason or f"exit={result.returncode}"
                    raise RunnerError(f"ABI guest failed: {target.name}: {detail}; log={result.log_path}")
                clean_logs[target.name] = result.log_path
                observations.append(parse_abi_log(result.log_path, linux=target.name == "linux",
                                                  programs=programs, hosted=config.hosted))
            except RunnerError as error:
                # A product assertion failure must not suppress the Linux
                # oracle run. Neither guest failing can ever count as a pass.
                failures.append(str(error))
            finally:
                rootfs.unlink(missing_ok=True)
    finally:
        base.unlink(missing_ok=True)
        for path in boot_copies:
            path.unlink(missing_ok=True)
    if priority_expected is not None and clean_logs.keys() == {"baseline", "linux"}:
        from .errno_comparison import compare
        try:
            kernel, contract = compare(clean_logs["baseline"], clean_logs["linux"], priority_expected)
            if kernel or contract:
                failures.append(f"errno disagreements: kernel={len(kernel)} {kernel}; contract={len(contract)} {contract}")
        except RunnerError as error:
            failures.append(f"errno attribution unavailable: {error}")
    if failures:
        raise RunnerError("; ".join(failures))
    if observations[0] != observations[1]:
        raise RunnerError("Linux and TheKernel ABI observations differ")
    return directory
