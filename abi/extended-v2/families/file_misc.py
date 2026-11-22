"""Ordinary private-file metadata and descriptor admission for r02.

All chmod variants request exactly 0600 on the fixture's new regular file;
V2_PATH must verify that its initial mode is already 0600. No ownership,
credentials, capabilities, special mode bits, xattrs or shared names change.
The at-variants use a relative existing leaf so correcting a bad directory
FD restores the intended target, rather than introducing another path error.
"""

_MODE = "0600"
_FLAGS = "0x40000000U"
_PATH_RULES = {
    "empty_path": {0: '""'},
    "long_path": {0: "v2.longpath"},
    "missing_component": {0: "v2.missing"},
}

CALLS = {
    "chmod": {
        "args": ["v2.file", _MODE],
        "rules": _PATH_RULES,
    },
    "fchmod": {
        "args": ["v2.fd", _MODE],
        "rules": {"fd": {0: "v2.closed"}},
    },
}

for _name in ("fchmodat", "fchmodat2"):
    _rules = {
        "empty_path": {1: '""'},
        "long_path": {1: "v2.longpath"},
        "missing_component": {1: '"absent"'},
        "dirfd": {0: "v2.closed"},
        "dirfd_type": {0: "v2.fd"},
    }
    # Every name remains relative. Long/empty name import errors compete with
    # descriptor admission; a missing leaf competes with its starting FD.
    # The two FD mutations are mutually exclusive and never paired together.
    _pairs = [(_path, _fd)
              for _path in ("empty_path", "long_path", "missing_component")
              for _fd in ("dirfd", "dirfd_type")]
    _args = ["v2.dfd", '"regular"', _MODE]
    if _name == "fchmodat2":
        _args.append("0")
        _rules["flags"] = {3: _FLAGS}
        _pairs.extend(("flags", _other) for _other in _rules if _other != "flags")
    CALLS[_name] = {"args": _args, "rules": _rules, "pairs": _pairs}
    if _name == "fchmodat2":
        CALLS[_name]["number"] = 452

CALLS["dup2"] = {
    # The nominal live same-FD operation cannot replace any descriptor. Each
    # emitted mutation uses only an already-closed sentinel or a private FD.
    # This error-check schema does not label successful same-FD calls as errors.
    "args": ["v2.fd", "v2.fd"],
    "rules": {
        "equal_missing_source": {0: "v2.closed", 1: "v2.closed"},
        "source_fd": {0: "v2.closed"},
        "target_limit": {1: "v2.closed"},
    },
    # All three report EBADF; combining them cannot distinguish precedence.
}

CALLS["pselect6"] = {
    # No signal argument pack and no selected descriptors: no mask changes,
    # signal generation, or readiness-dependent wait. Even unexpected
    # admission of the negative nfds case has a zero timeout.
    "args": ["0", "NULL", "NULL", "NULL", "&(struct timespec){0, 0}", "NULL"],
    "rules": {
        "negative_nfds": {0: "-1"},
    },
    # No invalid/nonzero timeout or signal-mask condition is introduced.
}
