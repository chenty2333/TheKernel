"""Ordinary lookup and file operations on private, user-owned objects.

The correct-dirfd counterfactual for a relative-fd mutation must resolve to
the intended object, not introduce another missing-path error.
"""
CALLS = {}
EMPTY, LONG, MISSING = '""', "v2.longpath", "v2.missing"
EXIST, NEW = "v2.file", "v2.dest"
BADFLAGS = "0x40000000"
def add(name, args, rules, pairs=(), number=None):
    CALLS[name] = dict(args=args, rules=rules, pairs=pairs)
    if number is not None: CALLS[name]["number"] = number

def path(i, keys=("empty_path","long_path","missing_component")):
    return {k:{i:e} for k,e in zip(keys,(EMPTY,LONG,MISSING))}
def rel(fd, p, leaf, keys=("dirfd","dirfd_type")):
    return {key: {fd:d,p:leaf} for key,d in zip(keys,("v2.closed","v2.fd"))}

for name in ("stat","lstat","statfs"):
    add(name,[EXIST,"v2.buf"],path(0))
add("chdir",["v2.dir"],{**path(0),"type":{0:EXIST}})
add("fstatfs",["v2.fd","v2.buf"],{"bad_fd":{0:"v2.closed"}})
for name in ("listxattr","llistxattr"):
    add(name,[EXIST,"v2.buf","sizeof(v2.buf)"],path(0,("empty_name","long_name","missing_component")))
add("flistxattr",["v2.fd","v2.buf","sizeof(v2.buf)"],{"fd":{0:"v2.closed"}})
for name, args, i, number in (
        ("newfstatat",["v2.dfd",EXIST,"v2.buf","0"],3,None),
        ("statx",["v2.dfd",EXIST,"0","0x7ffu","v2.buf"],2,332)):
    rules = {**path(1),**rel(0,1,'"regular"'),"path_flags":{i:BADFLAGS}}
    pairs = [("path_flags",k) for k in ("long_path","missing_component","dirfd","dirfd_type")]
    if name == "statx":
        rules.update(reserved_mask={3:"0x80000000u"},sync_type={2:"0x6000u"})
        pairs.extend((f,k) for f in ("reserved_mask","sync_type") for k in ("long_path","dirfd_type"))
    add(name,args,rules,pairs,number)

# No shared names or changes to guest configuration: each child owns its
# working directory, source inode and destination. Even an unexpected success
# can only touch that child's private fixture.
for name,args,i in (("open",[EXIST,"O_RDONLY","0"],0),
                    ("openat",["v2.dfd",EXIST,"O_RDONLY","0"],1),
                    ("creat",[EXIST,"0600"],0)):
    rules={"empty":{i:EMPTY},"too_long":{i:LONG}}
    pairs=[]
    if name!="creat":
        rules["create_dir"]={i+1:"O_CREAT | O_DIRECTORY"}
        pairs.append(("create_dir","too_long"))
    add(name,args,rules,pairs)
for name,i in (("mkdir",0),("mkdirat",1)):
    args=([NEW] if i==0 else ["v2.dfd",NEW])+["0700"]
    rules={**path(i), "already_exists":{i:EXIST},
           "missing_component":{i:'"absent/child"'}}
    if i: rules.update(rel(0,1,'"dest"'))
    add(name,args,rules)
for name,i in (("readlink",0),("readlinkat",1)):
    args=(["v2.dfd"] if i else [])+["v2.linkpath","v2.buf","64"]
    # readlinkat accepts an empty name only through its AT_EMPTY_PATH rule;
    # use an explicitly opened directory if testing a non-link.
    rules={"name_too_long":{i:LONG},"target_missing":{i:MISSING},
           "size":{i+2:"0"},"nonempty_not_link":{i:EXIST}}
    if i: rules.update(rel(0,1,'"sym"',("target_bad_fd","target_not_dir")))
    add(name,args,rules,[("size",k) for k in rules if k not in {"size","nonempty_not_link"}])
for name,i in (("unlink",0),("unlinkat",1),("rmdir",0)):
    base = "v2.emptydir" if name=="rmdir" else EXIST
    args=(["v2.dfd",base,"0"] if i else [base])
    rules=path(i,("name_empty","name_too_long","target_missing"))
    rules["parent_missing"]={i:'"absent/child"'}
    pairs=[]
    if i:
        rules.update(rel(0,1,'"regular"',("parent_bad_fd","parent_not_dir")))
        rules["unknown_flags"]={2:BADFLAGS}
        pairs=[("unknown_flags",k) for k in rules if k!="unknown_flags"]
    if name=="rmdir": rules["not_directory_victim"]={i:EXIST}
    add(name,args,rules,pairs)

for name,at in (("rename",False),("renameat",True),("renameat2",True),
                ("link",False),("linkat",True),("symlink",False),("symlinkat",True)):
    sym=name.startswith("sym")
    rename=name.startswith("rename")
    args=([EXIST,"v2.dfd",NEW] if at and sym else ["v2.dfd",EXIST,"v2.dfd",NEW]
          if at else [EXIST,NEW])
    src=0 if sym or not at else 1
    dst=len(args)-1
    s1,s2=(("target_empty_path","target_long_path") if sym else ("old_empty","old_too_long"))
    d1,d2=(("empty_path","long_path") if sym else ("new_empty","new_too_long"))
    rules={s1:{src:EMPTY},s2:{src:LONG},d1:{dst:EMPTY},d2:{dst:LONG}}
    pairs=[(s1,d2),(s2,d1)]
    if not sym:
        missing="source_absent" if rename else "source_missing"
        rules[missing]={src:MISSING}
        pairs.append((missing,d2))
    if at:
        dk=("dirfd","dirfd_type") if sym else ("new_parent_bad_fd","new_parent_not_dir")
        rules.update(rel(dst-1,dst,'"dest"',dk))
        pairs.extend([(s1,dk[0]),(s2,dk[1])])
        if not sym:
            sk=("old_parent_bad_fd","old_parent_not_dir") if rename else ("source_bad_fd","source_not_dir")
            rules.update(rel(src-1,src,'"regular"',sk))
            pairs.extend([(sk[0],dk[1]),(sk[1],dk[0])])
    if sym or not rename:
        k="already_exists" if sym else "existing"
        rules[k]={dst:EXIST}
        pairs.append((s2,k))
    if name in ("renameat2","linkat"):
        args.append("0")
        rules["unknown_flags"]={4:BADFLAGS}
        pairs.extend([("unknown_flags",s1),("unknown_flags",d2)])
    add(name,args,rules,pairs,316 if name=="renameat2" else None)

for name,args,i in (("utime",[EXIST,"NULL"],0),("utimes",[EXIST,"NULL"],0),
                    ("futimesat",["v2.dfd",EXIST,"NULL"],1),
                    ("utimensat",["v2.dfd",EXIST,"NULL","0"],1)):
    rules=path(i)
    if i: rules.update(rel(0,1,'"regular"'))
    pairs=[]
    if name!="utime":
        k="nsec" if name=="utimensat" else "microseconds"
        struct,limit=("timespec",1000000000) if name=="utimensat" else ("timeval",1000000)
        rules[k]={i+1:f"((const struct {struct}[2]){{{{0,{limit}}},{{0,0}}}})"}
        pairs=[(k,j) for j in rules if j!=k]
    add(name,args,rules,pairs)
