# The exact flag-only counterpart for two metadata queries

These are two of the 188 existing numeric differences, not new corpus cases.
The original r03 deduplication selected an earlier single for the same check
ID, but it used a *different* unknown bit. To decide the two order rows we
held the descriptor, ordinary relative pathname, and writable result object
fixed and changed just the flag word, from zero to the exact bit
`0x40000000`. The supplemental inputs are not counted toward the 1,036.

| r03 row | Zero flags, ordinary name | Exact bit, ordinary name | Zero flags, long name | Exact bit + long name |
|---|---|---|---|---|
| newfstatat:V2_PATH_FLAGS_AND_LONG_PATH (line 457) | success on both | EINVAL on both | ENAMETOOLONG on both | Linux EINVAL, Asterinas ENAMETOOLONG |
| statx:V2_PATH_FLAGS_AND_LONG_PATH (line 465) | success on both | EINVAL on both | ENAMETOOLONG on both | Linux EINVAL, Asterinas ENAMETOOLONG |

Linux root and nobody both gave these reference answers. Asterinas was run as
root; both named controls required by these inputs passed. Its independent
fd-table control still failed. The release paths explained in the
[original source review](../errno-triage-435-v0.19.0.md#s-newfstatat-and-statx)
report the flag and filename errors in different orders. Both rows now
qualify for Tier 2; this is not evidence that Asterinas accepts the flag.
The original streams and separate construction controls are in
`/home/ava/Documents/TheKernel/abi-results/extended-v2/r03/` and
`/home/ava/Documents/TheKernel/abi-results/extended-v2/r03-stat-selector-witness/`.
