"""Read a bounded ordinary file without following links in any path component."""

from contextlib import contextmanager
import os
from pathlib import Path
import stat


@contextmanager
def directory_fd(path):
    path = Path(path).absolute()
    if ".." in path.parts:
        raise ValueError("parent traversal is not permitted")
    flags = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW
    fd = os.open(path.anchor, flags)
    try:
        for part in path.parts[1:]:
            next_fd = os.open(part, flags, dir_fd=fd)
            os.close(fd)
            fd = next_fd
        yield fd
    finally:
        os.close(fd)


def read_regular(path, limit, *, read_only=False):
    path = Path(path)
    with directory_fd(path.parent) as fd:
        flags = os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW
        with os.fdopen(os.open(path.name, flags, dir_fd=fd), "rb") as stream:
            info = os.fstat(stream.fileno())
            if (not stat.S_ISREG(info.st_mode) or info.st_size > limit
                    or (read_only and (info.st_mode & 0o222 or info.st_uid != os.getuid()))):
                raise ValueError(f"not a bounded ordinary file: {path.name}")
            result = stream.read(limit + 1)
    if len(result) > limit:
        raise ValueError(f"oversized physical file: {path.name}")
    return result
