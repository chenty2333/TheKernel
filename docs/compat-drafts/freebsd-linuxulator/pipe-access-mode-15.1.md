# FreeBSD 15.1 Linuxulator: pipe access modes reported by `F_GETFL`

**Captured.** The fixed `pwrite64` control on 15.1-RELEASE amd64
(`linux64.ko`, uid 65534) passed its regular-file positioned-I/O checks,
then failed the private-pipe control: “the pipe ends did not have the expected
read/write modes.” That diagnostic covers a compound check of descriptor
numbers, `fcntl(F_GETFL)`, and file identity/type. The run did not log the
individual flags, identify which subchecks failed, or measure a pipe
`pwrite64()` errno. It is excluded from the errno comparison.

**Release source.** Linuxulator [`pipe()` and `pipe2()`][pipe] both call
`kern_pipe()`, which [initializes both ends with `FREAD | FWRITE`][ends].
Native [`F_GETFL`][getfl] [encodes][oflags] those bits as `O_RDWR`,
and [the Linuxulator translation][translate] exposes Linux `O_RDWR`.
Linux 7.2.3 [creates the read end as `O_RDONLY` and the write end as
`O_WRONLY`][linux-pipe]. The release source thus explains why the access-mode
predicate would reject these ends even if its other predicates passed.

**Ordinary consequence.** A Linux program inspecting `F_GETFL & O_ACCMODE`
cannot classify these descriptors as read-only and write-only as it would on
Linux. The fixed control rejected the pipe; no separate application
consequence or pipe I/O regression was demonstrated.

[pipe]: https://github.com/freebsd/freebsd-src/blob/release/15.1.0/sys/compat/linux/linux_file.c#L1685-L1721
[ends]: https://github.com/freebsd/freebsd-src/blob/release/15.1.0/sys/kern/sys_pipe.c#L502-L524
[getfl]: https://github.com/freebsd/freebsd-src/blob/release/15.1.0/sys/kern/kern_descrip.c#L643-L649
[oflags]: https://github.com/freebsd/freebsd-src/blob/release/15.1.0/sys/sys/fcntl.h#L181-L184
[translate]: https://github.com/freebsd/freebsd-src/blob/release/15.1.0/sys/compat/linux/linux_file.c#L1381-L1390
[linux-pipe]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/pipe.c?h=v7.2.3#n1042
