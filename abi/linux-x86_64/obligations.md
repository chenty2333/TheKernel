# Errno fixture generation obligations

From the repository root, with Python 3.11 or later:

```sh
python3 abi/linux-x86_64/obligations.py --summary
python3 abi/linux-x86_64/obligations.py --contract linux-open --contract linux-pkey_alloc
```

Omit `--contract` to list all models. The exporter joins the standalone
`errno.toml` checks to the exact condition IDs and labels selected by the
portable generator; it does not start a guest or read product or runtime
data. A condition is `generated` with a single-case label or `unbound` with
a reason. A contract with zero modeled checks has empty condition and pair
lists, not a synthetic successful fixture.

A pair appears once, in model row order (`earlier`, `later` are row positions,
not a precedence claim where the model is unordered). Each pair has one status:

| Status | Meaning |
| --- | --- |
| `generated` | The two checks have an emitted combined label with a specified model order and distinct numeric errnos. Generation alone does not show that the setup reached both predicates or that either guest ran. |
| `unordered` | The model does not specify an order within the group. A joint result, if collected, is observation-only. |
| `same-errno` | The two outcomes have equal Linux numeric errnos. An errno-only observation cannot discriminate priority. |
| `incompatible` | The existing bound constructions overwrite the same argument or explicitly conflict. This does not prove that every possible construction is incompatible. |
| `no-construction` | No joint case was emitted. `unbound` lists any members that lack single-case bindings; this does not show that the pair is impossible. |

For a small set of unbound conditions, `obligations.py` has explicit blocker
notes tied to the Linux v7.2.3 source site and condition ID: matched protection
key hardware, matched namespace/credential context, a specific allocation
failure, or a controlled concurrent cpuset change. These are prerequisites or
limits of the ordinary generator, not claims that the conditions cannot be
tested. Unsupported result encodings are distinguished from missing cases.
Other missing single cases say `not-implemented`; that default does not imply
an independent feasibility review. Do not infer blockers from errno names.

Summary counts separate modeled single conditions from pair candidates, which
include unspecified, indistinguishable and unconstructed pairs. Neither is a
source-site coverage denominator. Use `census.py` for independent source-site
review and [comparison.md](comparison.md) for runtime evidence. The focused
exporter tests are in `test_obligations.py`.

Identical cited Linux helper branches can be shared by many syscall models.
For verified allocator sites and the global file table limit the classifier
uses an exact (source range, Linux errno) pair and explains the missing
prerequisite. These are **not constructible by the ordinary deterministic
inputs used here**; this is not a statement of impossibility on Linux.
Allocation, host-wide exhaustion and process-local EMFILE are not substitutes
for one another. Unreviewed rows are still `not-implemented`, not silently
promoted into a special-hardware/privilege exception.
