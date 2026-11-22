# Asterinas v0.19.0: r03 follow-up to the errno triage

This addendum compares the existing r03 captures with [r02][r02], not
another run or a new conformance decision. The frozen registry, controls
source, and the raw observation, diagnostic, identity, and control streams
and exits are byte-identical for Linux root, Linux nobody, and Asterinas
root. Both Linux identities calibrated **1036/1036**. The comparison is
root to root; Asterinas still passes **3/4** controls, failing `fd_table`.
The strict all-controls decision is unchanged.

| Outcome | r03 rows |
|---|---:|
| Same errno or both successful | 755 |
| Single-condition difference (Tier 1) | 7 |
| Pure reported-error order (Tier 2) | 47 |
| Exact native dispatch gap (Tier 3) | 72 |
| Numeric difference, pending cause | 62 |
| No target result: descriptor-table construction | 55 |
| No target result: other construction | 38 |
| **Total** | **1036** |

The 72 observed `ENOSYS` still correspond to 16 source-confirmed missing
native numbers; only 19 exact labels belong to the older profile. The
38 other setup failures are not target-call `ENOSYS` observations. No
denominators are pooled across cohorts.

## Changed recipes and transferred grades

The two frozen C files, binding tables, and prerequisite tables identify
ten changed recipes. **Four** occur in the [188-row numeric index][rows].
All four were already pending; none of the ten changes touches a
source-graded row or any of its indexed single-condition counterparts.
Each changed recipe still names `pwrite64,fchdir`, both passed. The r02
grade and raw line pointers therefore carry to r03. For the affected
labels, the setup field in the r02 index remains historical; use the r03
freeze for actual resources.

| Divergent r03 label | Raw stdout line on both sides | Linux / Asterinas errno | Actual r03 change |
|---|---:|---|---|
| `readv:V2_ACCESS_MODE_AND_IOV_COUNT` | 649 | `EBADF` / `EINVAL` | A write-only regular file replaces the pipe's write end. |
| `sendfile:V2_INPUT_POSITIONED` | 736 | `ESPIPE` / success (`rc=0`) | Output is now the write end of a distinct pipe, not the regular file. |
| `sendfile:V2_INPUT_POSITIONED_AND_OUTPUT_FD` | 740 | `ESPIPE` / `EBADF` | The second pipe is constructed, but the call retains its invalid output descriptor. |
| `sendfile:V2_INPUT_FD_AND_NEGATIVE_POSITION` | 741 | `EBADF` / `EINVAL` | Valid output is now a pipe write end; the invalid input and negative position are unchanged. |

The other six changed recipes still agree numerically: `readv:V2_ACCESS_MODE`
now uses the same write-only regular file; `sendfile:V2_INPUT_FD` and
`sendfile:V2_NEGATIVE_POSITION` use the pipe output; `sendfile:V2_OUTPUT_FD`
and `sendfile:V2_NEGATIVE_POSITION_AND_OUTPUT_FD` construct the second pipe
but retain their invalid output arguments; and `read:V2_EVENTFD_SIZE` now
uses an eventfd initialized with a nonzero counter.

## Why 62 stay pending

- **14 earlier or adjacent rows:** six have a differing single-condition
  counterpart, so they cannot establish pure order; six directory-entry
  returns of zero do not establish whether entries were delivered to the
  visitor; two stat-family pairs lack an exact same-flag standalone case.
- **16 vector I/O and 19 socket rows:** the capture does not settle the
  exact target path for the descriptor, vector, flag, buffer, or provider
  conditions. In particular, the changed `readv` pair has agreeing
  access-mode-only and count-only observations, making it an order
  candidate, but this addendum adds no release-path proof.
- **13 other rows:** two `fadvise64` combinations and some of the three
  `sendfile` rows have a differing standalone condition. A zero-byte
  `sendfile` success is not evidence of a successful transfer. Five
  `epoll_ctl` rows still lack an explanation of pollability or event
  flags; the remaining three (affinity capacity, mapping, timer creation)
  have no established decisive target path here.

Original r03 streams and checked recipes are under
`/home/ava/Documents/TheKernel/abi-results/extended-v2/r03/`.
See [the r02 pending groups][pending] for the more detailed classifications
and source limits; the matching raw line numbers do not make r02's
fixture metadata applicable to the ten changed labels.

[r02]: ../r02/README.md
[rows]: ../r02/ordinary-differences.tsv
[pending]: ../r02/README.md#pending-groups
