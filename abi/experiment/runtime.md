# Evaluator-side common participant runtime

The runtime is shared and mounted read-only. A lane receives only its own
separately copied or reflinked writable work tree and cache. Do not mount
the original checkout, a host HOME, a compiled-product directory, a Cargo
home, a package storage root or any LTP/evaluator material.

## Stage from local installed inputs

Use the evaluator's pinned, already installed native tools. The staged
paths are `/home/ava/.cache/thekernel-trial/inputs/runtime` for the common
runtime and `/opt/cargo-vendor` inside that runtime for Cargo. The matching
`inputs/linux` and `inputs/man` are staged independently. The validated
working-directory placeholders are empty physical directories.

The guarded staging completed and published this runtime, including 409
lock-matching Cargo archive expansions (295,169,938 bytes of unpacked
crate content). The eight selected handlers, product Git, LTP, and supplied
treatment files are not runtime inputs. Staging is not compile or boot
admission.

Run this evaluator command while in the trusted original worktree. A
pending directory is not usable until the *guard* (not just its subprocess)
has returned zero.

```sh
inputs=/home/ava/.cache/thekernel-trial/inputs
source_base=/home/ava/Worktrees/TheKernel/errno-experiment-base
install -d -m 700 "$inputs"
env THEKERNEL_STATE_DIR=/home/ava/.cache/thekernel-targets/refactor-engineering \
    THEKERNEL_LOCAL_LANE=participant-runtime \
    python3 -I -B tools/dev/host_timing_guard.py --budget-seconds 600 \
      python3 -I -B abi/experiment/provision_runtime.py \
      --lock "$source_base/Cargo.lock" --output "$inputs/runtime.pending" &&
test ! -e "$inputs/runtime" &&
mv -T --no-clobber "$inputs/runtime.pending" "$inputs/runtime"
```

A nonzero or discarded staging attempt is not admitted. The tool neither
runs a compiler nor installs or downloads packages. It selects installed
shell/Git and native build binaries, their ELF shared-library closure,
owning RPMs' C headers, the one x86-64 GCC version, selected Clang/CMake
resources, and the pinned nightly's executable and target-library files.
The library closure includes installed GNU linker script operands as well
as ELF dynamic dependencies.
Cargo and rustc are the pinned binaries directly, not user Rustup shims.
The evaluator does not stage packager databases, logs, compiler products,
container entrypoints, host configuration or credentials. Runtime passwd,
group and NSS files contain minimal synthetic data. Native files are copied
or reflinked into independently permissioned files, never chmod'ed through
host hardlinks. Aliases are relative and must resolve inside the staged root.

The vendor tree derives solely from the projected `Cargo.lock` and matching
installed registry archives. Every archive is checked against the locked
Cargo package checksum, safely unpacked, and given Cargo's expected
directory-source checksum metadata. The vendor does not copy editable
registry/cache directories, registry indices, credentials or Git object
stores. One exact immutable vendor is shared by both arms; do not copy it
into each lane.

For each authorized independent lane, install the staged config
`runtime/opt/cargo-offline.toml` to that lane's own
`cache/cargo/config.toml`. Its relative role is fixed by the worker's
`CARGO_HOME=/cache/cargo`; the config replaces crates.io with the read-only
vendor and sets offline mode. The tool namespace forbids network
independently of Cargo's offline setting.

## Central no-model compile smoke

Run this smoke only through the actual sealed worker in the root-coordinated
slot; the worker takes the timing guard itself. Do not use a host shell as
a substitute. Use a disposable dry lane of the final shape, not a participant
lane.

Send the following shell body as the worker's `action=shell` JSON input
after installing the lane Cargo config:

```sh
set -eu
d=$(mktemp -d /cache/runtime-smoke-XXXXXXXX)
trap 'rm -rf "$d"' EXIT
mkdir "$d/src"
cat >"$d/smoke.c" <<'C'
#include <stdio.h>
int main(void) { return puts("sealed static C") < 0; }
C
/usr/bin/cc -std=c11 -static -O1 "$d/smoke.c" -o "$d/smoke-c"
readelf -h "$d/smoke-c" >/dev/null
if readelf -l "$d/smoke-c" | grep -q INTERP; then exit 1; fi
cat >"$d/Cargo.toml" <<'TOML'
[package]
name = "sealed-smoke"
version = "0.0.0"
edition = "2024"

[dependencies]
bitflags = { version = "=2.13.1", default-features = false }
TOML
cat >"$d/src/lib.rs" <<'RUST'
#![no_std]
bitflags::bitflags! {
    pub struct Flag: u8 {
        const READY = 1;
    }
}
pub fn value() -> u8 { Flag::READY.bits() }
RUST
cargo generate-lockfile --offline --manifest-path "$d/Cargo.toml"
cargo build --locked --offline --manifest-path "$d/Cargo.toml" \
  --target x86_64-unknown-none --target-dir "$d/target"
test -f "$d/target/x86_64-unknown-none/debug/libsealed_smoke.rlib"
printf 'sealed-C-and-Rust-compiled\n'
```

Require successful guarded exit and the terminal line; no smoke artifact
needs to be retained. This checks actual static C and target Rust
compilation plus a locked offline vendor lookup. It does not prove a
complete kernel link, kernel boot, independent holdouts, or guest
transport admission, which are separate gates.

## Trusted dry build and evaluator packaging

A cold kernel build is a separate trusted, no-model check. Only after the
worker dry actions release the disposable lane, use the same staged
runtime and policy, with an empty lane Cargo target/config. The trusted
adapter sends exactly `{"action":"build","body":""}` to the actual
worker. It uses the normal worker namespaces, cgroup, immutable mounts,
offline environment and the same fixed build as both arms. The named
build is bounded by 900 seconds of sandbox wall time, 600 seconds of
CPU per process, and 930 seconds for the whole worker; other actions
retain the ordinary 90-second sandbox deadline. Cargo output is private
action scratch and is removed; on a compile failure only its last
24,000 bytes are returned.

```sh
admission=/home/ava/Documents/TheKernel/abi-results/round4/experiment/_admission
config=/absolute/disposable/lane/control/worker.json
install -d -m 700 "$admission"
phase=cold
rc=0
python3 -I -B abi/experiment/build_dry_kernel.py --config "$config" --phase "$phase" \
    >"$admission/sealed-base-$phase.stdout" \
    2>"$admission/sealed-base-$phase.stderr" || rc=$?
printf '%s\n' "$rc" >"$admission/sealed-base-$phase.exit"
```

After a successful guarded cold build and before modifying that output,
package its ELF in the evaluator. With the same disposable target/cache,
set `phase=warm` and repeat the scoped command with a fresh name. The warm
phase makes one comment-only kernel-source edit, rebuilds the real kernel
with warm dependency artifacts, and restores the input file. It is not a
cached no-op and does not enable Rust incremental codegen. Both commands
record the observed public worker call duration (including admission and
namespace setup) in stdout.

An admitted build must return zero and report the linked x86-64 ELF. A raw
ELF is not a boot or an application result. Package the accepted 1 GiB Q35
ELF as a drive-mode ESP with the standard evaluator-side tools; do not
place the ESP, staged stock rootfs, judge inputs or admission logs in the
participant runtime or lane. Keep the build cache exclusive to this
disposable lane rather than seeding any enrolled run with it.
