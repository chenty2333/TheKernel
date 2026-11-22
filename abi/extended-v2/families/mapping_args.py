"""Public, bounded mapping argument checks on owned memory only."""

_PAGE_LEN = "4096"
_INSIDE_PAGE = "((unsigned char *)v2.page + 1)"
# Only use unaligned addresses with zero extent. A target that tolerates
# alignment still cannot be asked to round a positive range past our page.
_UNALIGNED_EMPTY = {0: _INSIDE_PAGE, 1: "0"}

CALLS = {
    "mmap": {
        # NULL is the allocator's address hint, never a fixed request. If
        # a target admits a malformed call, at most one fresh private page
        # is requested and nothing ever touches the resulting mapping.
        "args": ["NULL", _PAGE_LEN, "PROT_NONE", "MAP_PRIVATE", "v2.fd", "0"],
        "rules": {
            "offset_alignment": {5: "1L"},
            "file_descriptor": {4: "v2.closed"},
            "zero_length": {1: "0"},
        },
        "pairs": [("offset_alignment", "file_descriptor"),
                  ("file_descriptor", "zero_length")],
    },
    "msync": {
        "args": ["v2.page", _PAGE_LEN, "MS_ASYNC"],
        "rules": {
            "unsupported_flags": {2: "(MS_ASYNC | 0x40000000U)"},
            "unaligned_start": _UNALIGNED_EMPTY,
            # The page is private anonymous storage with no file to flush.
            "conflicting_sync": {2: "(MS_ASYNC | MS_SYNC)"},
        },
    },
    "munmap": {
        "args": ["v2.page", _PAGE_LEN],
        "rules": {"empty_rounded_range": {1: "0"}},
        # An unaligned zero-length variant would also have an empty range;
        # a positive unaligned range could round beyond the private page.
    },
    "mprotect": {
        "args": ["v2.page", _PAGE_LEN, "(PROT_READ | PROT_WRITE)"],
        "rules": {
            "unaligned_start": _UNALIGNED_EMPTY,
            "unsupported_protection": {2: "(PROT_READ | PROT_WRITE | 0x40000000U)"},
        },
        # No grow bits: a tolerant target must not extend a protection
        # change over any adjacent range or merged VMA.
    },
    "mincore": {
        "args": ["v2.page", "0", "v2.buf"],
        "rules": {"unaligned_start": {0: _INSIDE_PAGE}},
    },
    "madvise": {
        "args": ["v2.page", _PAGE_LEN, "MADV_NORMAL"],
        "rules": {
            "unsupported_behavior": {2: "0x40000000U"},
            "unaligned_start": _UNALIGNED_EMPTY,
        },
    },
}
