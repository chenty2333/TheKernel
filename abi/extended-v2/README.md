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

Compile the generated standalone C for native x86-64 with the same static
musl toolchain, take the separate original four-control executable, and freeze
those inputs **before** the first guest observation. Preserve Linux root and
65534 separately. Never substitute host libc/kernel results. Setup errors,
abnormal exits and absent markers are not observed errno values. If any
reference expectation differs, archive the first register and captures, use
the source-backed calibrate.py --triage ledger, then create a new revision.
Do not run this composite ELF on FreeBSD: it embeds baseline calls on that
target's exclusion list.
