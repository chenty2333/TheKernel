# Compare portable x86_64 Linux errno observations

From the repository root, generate the standalone C program and expectations
together; keep the outputs under `/home`:

```sh
python3 abi/linux-x86_64/generate_errno.py --output errno.c --registry registry.json
cc -O2 -static -o errno-probe errno.c
```

Build the Linux x86_64 ELF once using a Linux toolchain. Copy that **same
binary** to the pinned Linux reference and the target's x86_64 Linux ABI
environment. Use matching inputs, privileges, and fixture prerequisites; the
reference release and actual target configuration are facts to check outside
the comparator. On each side, capture the fixture's unmodified stdout, stderr
and actual process exit status separately, for example:

```sh
status=0
./errno-probe >fixture.stdout 2>fixture.stderr || status=$?
printf '%s\n' "$status" >fixture.status
```

Copy the captures without a console or pseudo-terminal. Do not pass boot logs
or edit them into a substitute for captured stdout. With those outputs named
by side, compare them on any host with Python 3.10 or later:

```sh
python3 abi/linux-x86_64/compare.py --registry registry.json \
  --linux-exit "$(cat linux.status)" --target-exit "$(cat target.status)" \
  linux.stdout target.stdout
```

The bare stream has one ASCII/LF `ERRNO_OBS LABEL rc=N errno=N` per registry
label, in registry order, followed by a unique terminal `ERRNO_COMPLETE`.
`rc=-1` carries a positive Linux errno; nonnegative `rc` carries errno zero.
Only the errno (including zero for unexpected success) is compared: returned
descriptor numbers and other nonnegative return values are not equivalent to
errno claims. A terminal `ERRNO_SETUP_ERROR LABEL` and nonzero exit report
fixture setup/cleanup failure; details are in fixture stderr. A successful
fixture exit means collection completed, not that its observations matched.

| Exit | Interpretation |
| --- | --- |
| 0 | All registered observations calibrated on Linux **and** matched by the target. |
| 1 | Linux calibration or calibrated target comparison disagrees. |
| 2 | Invalid registry, unusable/malformed capture, setup failure, missing observation, or unsuccessful fixture exit. No comparisons are scored. |
| 3 | Complete captures with no scored disagreements, but at least one explicitly unscored or documented-unsupported result. This is not a full pass. |

`linux-calibration-disagreement` means Linux did not return the registered
expectation. Investigate the reference release/configuration, inputs, fixture,
and model before attributing the cause. `uncalibrated-difference` records a
numeric target-vs-Linux difference at such a label but does not score it.
`target-unexpected-enosys` is a calibrated target difference, not a skip.

If the registry documents `"unsupported": {"profile-name": "reason"}` on a
case, a target `ENOSYS` can be reported as `documented-unsupported` **only**
when you select that exact, verified `--target-profile profile-name` and Linux
calibrates. The comparator does not detect profiles or infer lack of support
from the observed errno. A registry can also document an uncertain case with
`"expected_errno": null, "unscored": "reason"`; it still needs observations
from both guests. The generated fixture expectations are the authority; do
not override them to make a run pass.

This is a portable interpretation of a finite errno fixture set, not a boot
test or a replacement for TheKernel's expanded acceptance suite, which
retains its legacy 68 observations. The separate boot runner still validates
its watchdog interval, guest identity/completion, and ABI case/assertion/exit
records. To exercise the
standalone comparator without guests, use `python3 abi/linux-x86_64/test_compare.py`.

Before loading any candidate result, run
`python3 calibrate.py --registry pre.json --linux-exit 0 linux-pre.stdout`
with the **actual** process status from the authenticated Linux adapter. Its
JSON separates disagreements that still need investigation from source-backed
contract and fixture diagnoses. A mismatch remains a mismatch even after it
has been explained. To classify an initial mismatch, pass `--triage file.json`:
an array of records with `label`, `previous_errno`, `linux_errno`, `kind`
(`contract` or `fixture`), `cause` (shared root cause ID), `why`, and a
7.2.3 `source` path and line. Reusing stale decisions is an error. Keep this
registry, Linux capture, and original source revision; rerun the corrected
suite in a different output location. Do not reuse adjudications as waivers.

When Linux *itself* is specified to return ENOSYS, that is a scoreable Linux
expectation, not a target exemption: the registry must explicitly document
the condition in `reference_enosys`. An unsupported-target declaration cannot
also apply to that expectation.

Release-specific absence can be kept separate from the input/expectation
registry. For a **verified** FreeBSD 15.1-RELEASE amd64 Linuxulator capture,
add `--target-profile freebsd-15_1-linuxulator --profile-file profiles/freebsd-15.1-linuxulator.json`
(paths relative to this directory). Its two source-backed DUMMY syscalls can
then account for an observed ENOSYS as unsupported. This does not alter the
ELF, the Linux calibration, or the original per-case numbers. It never
classifies other errors, setup failure, or a missing capture as unsupported.

For a verified Linux/amd64 **gVisor release-20261116.0** capture, run once
without a profile for raw numeric differences and again with
`--target-profile gvisor-release-20261116_0 --profile-file profiles/gvisor-release-20261116.0.json`.
This release's table implements `sched_rr_get_interval` with an unconditional
EPERM stub and lacks a registered `cachestat` implementation (ENOSYS). For the original 423-case study without `cachestat`, use its archived profile at revision `a10132ae`; the profile reader rejects declarations that do not apply to the input corpus. A release declaration may name one exact `constant_errno` for
such a documented absent call (default: ENOSYS). Only a **calibrated numeric
mismatch** with that exact return on the named syscall and target changes
category. Success, another errno, a permission branch in a real
implementation, a failed setup, and output from an unspecified release are
not evidence for this classification. Unsupported is not a pass. Linux
expectations, case selection, complete-stream requirements and the unprofiled
run stay unchanged.
