"""Small, privately owned SysV IPC objects. No sleeps, namespace changes or quotas."""
MSG = "&(struct {long type; char data[4];}){.type=1}"
SEMWAIT = "&(struct sembuf){.sem_num=0,.sem_op=0,.sem_flg=IPC_NOWAIT}"
CALLS = {
    "msgsnd": {
        "args":["v2.msgid",MSG,"1","IPC_NOWAIT"],
        "rules":{"size_or_id":{0:"-1"},"type_value":{1:"&(struct {long type; char data[4];}){0}"}},
    },
    "msgrcv": {
        # A two-byte type-1 message is sent (and checked) during setup.
        "args":["v2.msgid",MSG,"4","1","IPC_NOWAIT"],"message":"seeded",
        "rules":{"id_or_size":{0:"-1"},"message_size":{2:"1"},"empty_nowait":{3:"2"}},
    },
    "msgctl":{"args":["v2.msgid","IPC_STAT","v2.buf"],
              "rules":{"negative_id":{0:"-1"},"unknown_command":{1:"999"}}},
    "shmctl":{"args":["v2.shmid","IPC_STAT","v2.buf"],
              "rules":{"negative_id":{0:"-1"},"unknown_command":{1:"999"}}},
    "semctl":{"args":["v2.semid","0","SETVAL","0"],
              "rules":{"negative_id":{0:"-1"},"unknown_command":{2:"999"},
                       "setval_range":{3:"32768"},"setval_index":{1:"1"}}},
}
for name in ("semop","semtimedop"):
    args=["v2.semid",SEMWAIT,"1"]
    rules={"empty_operations":{2:"0"},"negative_id":{0:"-1"},
           "index":{1:"&(struct sembuf){.sem_num=1,.sem_op=0,.sem_flg=IPC_NOWAIT}"},
           "operation_nowait":{1:"&(struct sembuf){.sem_num=0,.sem_op=-1,.sem_flg=IPC_NOWAIT}"}}
    pairs=[]  # no index or queue state is selected by a nonexistent object
    if name=="semtimedop":
        args.append("&(struct timespec){0}")
        rules["timeout_value"]={3:"&(struct timespec){.tv_nsec=1000000000}"}
        pairs.extend((("timeout_value","index"),("timeout_value","operation_nowait")))
    CALLS[name]={"args":args,"rules":rules,"pairs":pairs}
