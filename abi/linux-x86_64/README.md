# Linux x86-64 errno report order

`errno.toml` describes native x86-64 errno reporting in Linux v7.2.3.
Each `[[contract]]` has a unique `id` identifying a Linux syscall or a named
Linux profile and one `[contract.errno_model]` table. The file needs no
TheKernel handlers, configuration, cells, or test registry. Contract order is
preserved so consumers can produce deterministic output.

- `source` gives the Linux source location for the modeled behavior.
- `scope` is `entry_subset` for a bounded model, `all_reported` for the reviewed
  report paths in the described profile, or `no_errno`, `noreturn`, or
  `restores_context` for special cases with empty `checks`. A subset does not
  claim all failures are modeled.
- `checks` gives the errno, argument or process resource, condition, and Linux
  source for each check. Rows describe **report** order, not the order Linux
  acquires inputs. `report_at` can point to a later consumer of a saved result.
  Adjacent checks with the same `unordered` group do not specify relative
  priority. The optional `mask` and `mask_test` describe bit tests.
- `result_encoding = "zero_extended_i32"` distinguishes a logical 32-bit error
  returned zero-extended in RAX. A `fixture` names a supported input construction,
  not the expected errno; that comes from the ordered model.

From this directory, read ordered records with Python 3.11+ and no third-party
packages:

```sh
python3 -c 'from linux_errno_spec import load_contracts; print(len(load_contracts()))'
```

`load_contracts` checks the file shape and unique IDs. The errno tooling also
validates model rows and fixture compatibility. TheKernel's separate static
gate checks that the product ledger covers exactly these IDs and can verify
source locations against the pinned Linux release. Neither a valid model nor
a source citation proves that any runtime test ran.

### Source completeness and executable coverage are separate

Generate the full table with `python3 census.py --linux /path/to/linux-7.2.3 --format tsv`.
The independent inventories under `sites/` count physical errno-producing
decisions per syscall, after native dispatch. They do not count a helper's
propagation of the same error again. Independent failed operations jumping to
the same return are different sites; reaching the same predicate twice is one
site. Public errno and source-site counting are not interchangeable. For
example, two distinct getcpu stores can fail but both report EFAULT. A known
site can map to zero, one or several model conditions. A configured provider
boundary is not a claim about other Linux configs. A zero denominator is
reported only for a genuinely closed path without error sites. Blank/JSON null
denominators mean unknown, **not** zero or a fully modeled path. No percent
is computed across unknown denominators.

See [obligations](obligations.md) for constructing single and overlapping
inputs; [comparison](comparison.md) for Linux-first calibration and portable
result capture. Neither report depends on TheKernel. A mismatch with Linux is
not by itself evidence that the contract rather than the fixture was wrong.

With `--linux` the table also includes the independently bound native numbers
and a separate entry-only count of direct literal returns. See
[entry-site semantics](entry-sites.md): even a fully scanned wrapper with no
literal return sites may propagate many provider errors. Citation overlaps
are *candidates*, not additions to `covered_sites`.

For example, native syscall 471 is bound here to the default reference
configuration (`CONFIG_RSEQ_SLICE_EXTENSION=n`), **not** to an assertion that
Linux never implements it. In an enabled configuration its native entry
(`kernel/rseq.c:812-817`) consumes the calling thread's yield indicator and
returns zero or one; the body has no ordinary errno site. That profile's
successful observations are not negative-errno test cases.

See [target adapters](targets.md) for the release pins and guest capture interface.

### Select a separate calibration cohort

The standalone generator accepts repeatable, exact canonical contract IDs:

```sh
python3 generate_errno.py \
  --contract linux-cachestat --contract linux-getcwd \
  --output /private/work/followup.c --registry /private/work/followup.json
```

The selected contracts stay in spec order, regardless of option order.
Unknown IDs, duplicate selections, and selected contracts without executable
fixtures fail before either output is written. There is no wildcard or name
alias. Omitting `--contract` still generates the entire corpus; `--controls`
does not accept a selector. Selection uses the same fixture construction,
observation stream and registry generation as the default program.

Selected standalone programs instantiate only the shared C fixture-library
definitions their cases need, including explicit helper dependencies. This
supports the same strict `-std=c11 -Wall -Wextra -Werror -O2 -static` build as
the full corpus, without unused-warning exceptions or artificial calls.
Default, older-spec and nominal-control rendering retains the original
preamble text; the selection guards are only active for selected output.

The cachestat/getcwd follow-up adds 12 bounded observations, yielding 435 in
the full corpus. It is a new cohort requiring its own Linux calibration;
this does not update the archived 423-input experiment or its verdicts.
See [fixture notes](fixture-notes.md) for source conditions and prerequisites.
