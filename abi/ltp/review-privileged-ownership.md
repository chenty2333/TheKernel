# LTP 20260529 ownership and identity profiles (source review only)

These are independent candidate batches, not members of the A–F allowlist and
not runtime results. Use only the listed direct, no-argument invocations.
Never append the root table to a manifest launched by the existing
`nobody` runner. Conversely, do not use a root run as the reference for the
six separate [non-root candidates](review-nonroot-ownership.tsv).

## Root admission

The [root table](review-privileged-ownership.tsv) assumes a disposable,
offline, native x86-64 Linux-ABI guest with guest-private writable storage.
Start every invocation in a fresh child with real/effective/saved UID
`0/0/0`, GID `0/0/0`, and supplementary groups exactly `[0]`.
These are guest credentials only. Use ordinary guest-root semantics for
the selected operations (in particular CHOWN, DAC_OVERRIDE, FOWNER, FSETID,
SETUID and SETGID), with default capability treatment when a process
changes UID. A namespace or filesystem that masks these operations does not
silently substitute for the stated profile. No case needs
mount/device, module, security-policy, or host-account changes.

Ensure the guest-local account/group inputs in each row match. Here
`nobody=65534:65534` denotes the passwd UID and primary GID; a numeric UID
or GID used only as an inode owner/group does not need an account. The two
`users=100` cases have a source fallback to the local `daemon` group; this
profile fixes the `users` branch so results don't mix different fixture IDs.
For `getgroups03`, the guest's group file must not list root as a member
outside GID 0. All LTP invocations run separately so one leaf's permanent
credential drop or supplementary-group update cannot leak into the next.

Use an ordinary writable private scratch filesystem with no setgid
inheritance on the scratch parent and no id-mapping, default ACLs, or
permission emulation. Scratch objects in this batch are data only; never
execute them. Pre-existing private scratch may be `nosuid,noexec`;
the tests check mode bits, not privilege on execution. Ancestor directories
must be traversable by the dropped guest UID when required. The pinned
[LTP temporary-directory helper](https://github.com/linux-test-project/ltp/blob/20260529/lib/tst_tmpdir.c#L241-L270)
creates the leaf's own directory and sets its permissions before setup.
The [LTP supervisor](https://github.com/linux-test-project/ltp/blob/20260529/lib/tst_test.c#L1800)
runs the modern test body in a separate process; a leaf without an explicit
restore ends its credential changes at process exit. Only designated fixture identities may write in scratch; keep raw result
paths under the trusted guest supervisor.

If later admitted, use separate inputs, guest disks, and result accounting,
with the host timing guard and native Linux calibration first. An unmet
profile precondition is not a test failure or an unsupported syscall.
Nothing here admits FreeBSD or a privileged LTP run on the host. No
execution or build was performed by this review.

## Non-root admission

The non-root table assumes the current private `nobody` profile:
real/effective/saved UID and GID all 65534, supplementary groups `[65534]`,
and files created by that user with no setgid parent changing the
initial group. These rows make no identity changes to another account.
