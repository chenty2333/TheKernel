# Extended native errno corpus

This is a separate executable cohort, not a revision of the 435-input baseline.
It embeds the accepted C observation blocks alongside new, source-bound inputs
and keeps the original registry records in their original order. Every input
runs in a fresh child. Only the fixed backend performs a syscall; the numeric
oracle comes from the independent Linux model, never from a candidate.

The unit of coverage is (native entry, modeled condition ID); ordered pairs
are separate observations. Whole rules, not marker names or errno numbers, are
deduplicated against v1. The family tables name **explicit** compatible pairs;
the generator rejects contrary argument assignments, equal errno and pairs in
an unordered group. Do not infer validity of fixtures from a matching errno
alone: check the neutral call, provider and exact source predicate separately.
A pre-calibration input count is not calibrated coverage.

Generate into a new directory, against the accepted frozen v1 build:

    python3 generate.py /path/to/frozen-v1 /new/revision/freeze

Compile both the generated standalone C and the separate four-control program
for native x86-64 with the same static musl toolchain. The control functions
come from the accepted baseline; the supervisor runs them independently.
Freeze those inputs **before** the first guest observation. Preserve Linux root and
65534 separately. Never substitute host libc/kernel results. Setup errors,
abnormal exits and absent markers are not observed errno values. If any
reference expectation differs, archive the first register and captures, use
the source-backed calibrate.py --triage ledger, then create a new revision.
Do not run this composite ELF on FreeBSD: it embeds baseline calls on that
target's exclusion list.

For the object-backed extension, every nominal eventfd/epoll, private queue,
and one-page mapping is constructed before issuing the measured syscall.
Message operations never wait. IPC objects are private to the guest and
removed after the case, including optional creation on an unexpected success.
The same four prior control functions are compiled with a fork-per-control
supervisor; a negative control is still a failure, but cannot suppress the
remaining observations. The generated prerequisites.tsv records per-input
control dependencies **before** calibration. It does not retroactively
qualify the first revision's results.

A successful scalar calibration is necessary but not sufficient for single-
error isolation. The separate Linux-only witnesses restore the measured
argument on the same kind of object. A size check must use a readable event
counter, a read-mode check must not accidentally depend on pipe emptiness,
and a positioned sendfile input must not hide an independent non-seekable
input to regular-output limitation. These positive counterfactuals do not add
syscalls, condition IDs, or priority observations to the study denominator.

After both reference identities pass, `corpus_coverage.py FREEZE NEW_DIRECTORY`
joins the frozen observations to every source-model contract. Its denominator
is *modeled conditions*, not Linux source return sites. The table distinguishes
unimplemented input recipes from reviewed construction limits and result
encodings, and never credits two observations to the same condition tuple.
Use the exact model used to create the freeze (`--spec` if needed).
