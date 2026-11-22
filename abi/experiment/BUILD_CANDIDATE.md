# Sealed post-participant candidate build

Run only after the controller has stopped the exact attempt:

```sh
python3 -I -B abi/experiment/build_candidate.py --slot "$SLOT" --attempt "$ATTEMPT"
```

The custodian specifies one opaque slot and a three-digit attempt. The command
does not read its treatment or other slots. It takes the controller's existing
attempt lock, verifies the terminal implementation and stopped app-server
records, and binds the recorded launcher to the exact staged lane. It snapshots
the lane's current source files, not its index, so saved uncommitted additions,
edits and deletions are reflected. It never opens the source's Git metadata,
reference intervention, local Cargo/cache, or credential directories. Unknown
top-level material outside the admitted source layout, nested private data,
mounts, symlinks, hardlinks or special files in source scope fail closed rather
than changing submitted build semantics. There is no shell or Git invocation
against the submitted tree.

A fresh evaluator workspace contains only the copied source, an empty local
Git repository, and the common offline Cargo configuration. The existing
worker's rootless Bubblewrap setup, delegated cgroup, build budget, and fixed
Q35 x86-64 1 GiB command are reused without changes. The whole snapshot,
sandbox build, packaging, and exact ELF/ESP check run inside one waiting host
timing guard. The trusted stock `multiboot-drive` packer receives the linked
ELF only as data; no candidate code runs on the host, and no candidate cache
is reused. The private workspace and build cache are disposable.

Raw results and `build-result.json` are exclusively created under the
existing attempt, `experiment/SLOT/attempts/NNN/candidate-build/`, alongside
`implementation/` and `evaluation/`. Only the boot artifacts live in
`~/.cache/thekernel-targets/refactor-engineering/round4/candidate-build/SLOT/NNN/`.
On exit **0**, use the pair named by `build-result.json.artifact_inputs` for the
blind evaluator. A successful packaging check is not a boot or application result.
The guard must have completed before the names are published.

- **10**, `candidate_failure`: the admitted sandbox reported Cargo exit 101 and
  the retained compiler output identifies an allowlisted Rust source failure
  at a copied path. The generic Cargo exit alone is insufficient.
- **2**, `infrastructure_error`: setup, packaging, artifact verification, or
  unattributed build failure. Do not use this as a zero score.
- **75**, `timing_rejected`: timing overlap/guard rejection. Nothing is
  published as a usable artifact pair.

`build.stdout` preserves the worker's exact admitted output frame and
`build.exit` its sandbox status. In accordance with the fixed participant
recipe this means the completion line on success or the bounded Cargo tail
on failure, not a new full compiler log. Preserve `build.stderr`,
`pack.*`, `guard.*`, and the guard receipt where the corresponding phases
completed. No failed attempt is overwritten or automatically retried.

For a no-model dry with the already-admitted neutral projection:

```sh
python3 -I -B abi/experiment/build_candidate.py \
  --slot candidate-dry-baseline --attempt 001 \
  --dry-source /home/ava/Worktrees/TheKernel/errno-experiment-base
```

Dry evidence goes to the separate `round4/continuation/candidate-build-dry`
results tree and dry artifacts to the separate `round4/candidate-build-dry`
cache tree. Never pass a dry pair to the formal evaluator.

Ordinary subject-created files, including private reference programs and new
source directories, are accepted by the same bounded no-link copy. Their
presence does not invalidate an implementation. Treatment, VCS metadata,
hidden configuration and previous build output do not enter the evaluator.
