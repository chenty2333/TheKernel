"""Small public query and resource-argument cases, native x86-64."""

CALLS = {
    "ioctl": {
        # The reference operation on a private pipe just queries the queued
        # byte count. It does not address any hardware or driver command set.
        "args":["v2.pipefd[0]","FIONREAD","v2.buf"],
        "rules":{"descriptor":{0:"v2.closed"}},
    },
    "file_getattr": {
        "number":468, "args":["v2.dfd",'"regular"',"v2.buf","24","0"],
        "rules":{"at_flags":{4:"0x40000000u"},"size_large":{3:"4097"},
                 "size_small":{3:"23"},"empty_name":{1:'""'},"long_name":{1:"v2.longpath"},
                 "relative_fd":{0:"v2.closed"}},
        "pairs":[("size_large","at_flags"),("size_large","empty_name"),
                 ("size_small","long_name"),("at_flags","relative_fd")],
    },
    "sysfs": {
        # Legacy SYSFS_SYSCALL=Y ref kernel. Command 3 only counts names.
        "args":["3","0","0"], "rules":{"command":{0:"99"},"long_name":{0:"1",1:"v2.longpath"},
                "unregistered":{0:"1",1:'"abi-v2-no-such-filesystem"'}},
    },
    "membarrier":{"args":["0","0","0"],   # QUERY, no barrier or registration
                  "rules":{"other_flags":{1:"2"},"unsupported_command":{0:"0x40000000"}}},
    "get_mempolicy":{
        "args":["v2.buf","NULL","0","NULL","0"],
        "rules":{"output_maxnode":{1:"v2.buf + 32"},"unsupported_flags":{4:"0x100U"},
                 "allowed_mask_combination":{4:"5U"},"address_without_flag":{3:"v2.page"}},
    },
    "timer_create":{
        # No queued signal, no armed timeout. Any created timer is private
        # to this child and is reclaimed on exit.
        "args":["CLOCK_MONOTONIC","&(struct sigevent){.sigev_notify=SIGEV_NONE}","v2.buf"],
        "rules":{"clock":{0:"2147483647"},"timer_support":{0:"CLOCK_MONOTONIC_RAW"}},
    },
    "timer_settime":{
        "args":["v2.timerid","0","&(struct itimerspec){0}","NULL"],
        "rules":{"null_input":{2:"NULL"},"timer":{0:"-1"},
                 "timespec":{2:"&(struct itimerspec){.it_value={.tv_nsec=1000000000L}}"}},
    },
    "close_range":{
        # A single private descriptor. Even if unsupported bits are ignored,
        # CLOEXEC changes this child alone and it never calls exec.
        "number":436,"args":["v2.fd","v2.fd","4U"],
        "rules":{"flags":{2:"0x40000004U"},"reversed_range":{0:"v2.fd + 1U"}},
    },
    "setrlimit":{
        # The original soft/hard limits are read, not guessed. No valid
        # input asks to raise either limit.
        "args":["RLIMIT_NOFILE","&v2.limit"],
        "rules":{"resource":{0:"2147483647"},"soft_above_hard":{1:"&(struct rlimit){2,1}"}},
    },
    "semget":{"args":["IPC_PRIVATE","1","0600"],"rules":{"new_count":{1:"0"}},
              "cleanup":"new-sem"},
    "shmget":{"args":["IPC_PRIVATE","4096","0600"],"rules":{"new_size":{1:"0"}},
              "cleanup":"new-shm"},
}
