# Application acceptance

This suite runs the same userspace on TheKernel and Linux 7.2.3. It verifies
application results, not elapsed times or complete Linux ABI coverage. Prepare
one x86_64 **product shell** ext4 image. The runner checks the staged workload
scripts against this checkout, uses an identical private writable copy for
each VM, and discards both copies after execution. Do not modify the source
image while it is being tested.

```sh
./tools/thekernel.py test --suite apps --accel kvm --memory 4G \
    --rootfs "$shared_rootfs"
```

Use `--app tcc --app glibc` (or other names below) for an explicit subset. With
no filter, all ten shell workloads are mandatory. A missing executable, image,
or script, mismatched script, timeout, missing or duplicate result, nonzero
exit, or unclean shutdown does not pass. A subset does not give a verdict for
the other workloads. `--no-build` requires both matching existing ESPs and the
explicit Linux kernel path; otherwise the product builds its application
oracle and both ESPs for you.

When KVM is unavailable, explicitly choose `--accel tcg` for a correctness
diagnostic. The two emulated guests use the same image, workload scripts,
assertions and shutdown rules, but the result is not KVM acceptance or
performance evidence. This choice has its own Linux ESP and run directory.

## Prepare the shared shell rootfs

For the nine packaged applications other than Podman:

```sh
state=${THEKERNEL_STATE_DIR:-"$HOME/.cache/thekernel-targets"}
export THEKERNEL_STATE_DIR="$state"
tools/build/build-apps-rootfs.sh --output "$state/applications.ext4"
./tools/thekernel.py test --suite apps --accel kvm --smp 4 --memory 4G \
    --rootfs "$state/applications.ext4" --timeout 900 \
    --app tcc --app glibc --app gcc-make --app python --app sqlite \
    --app postgresql --app nginx --app apk --app git
```

The builder authenticates Alpine v3.24 APKs against the pinned base release's
keys and Fedora toolchain RPMs against the Fedora 44 release key and their
byte pins. It builds SQLite's official `speedtest1` from checksum-verified
3.53.4 source.

Pass `--with-podman` to include the signed containers closure and the
offline image in a single shell rootfs for all ten applications:

```sh
tools/build/build-apps-rootfs.sh --with-podman --output "$state/applications-with-podman.ext4"
./tools/thekernel.py test --suite apps --accel kvm --smp 4 --memory 4G \
    --rootfs "$state/applications-with-podman.ext4" --timeout 900
```

The combined builder rejects conflicting runtime files instead of allowing
one payload to overwrite another. Without `--with-podman`, omitting
`--app` still requests all ten workloads and will fail the missing fixture.

For a manually assembled image:

Use the usual `tools/build/build-rootfs.sh` to retain the product's static
BusyBox, shell entry point, accounts, and test helpers. It stages the checked-in
workload scripts in `/opt/thekernel-tests/apps`. The rootfs builder can accept a
prepared guest-only overlay via `THEKERNEL_ROOTFS_TOOLS_DIR`; set
`THEKERNEL_TOOLCHAIN=containers` when including the containers payload so the
builder restores the signed user-ID helper file caps inside the image. Use a
large enough `--size-mb` for the complete overlay **and** writable scratch, and
keep build/staging images on persistent storage under the normal cache root.
Do not merge packages over the image's init, shell or BusyBox entry points.

The existing `tools/build/build-guest-tools.sh --payload NAME --output DIR`
stages `tcc`, `gcc` (including `glibc`), and `containers` separately. For a full
image, assemble these trees and the application packages into one overlay,
retaining the containers file-capability manifest and preserving symlinks
and distinct musl/glibc libraries. Check conflicting paths rather than
overwriting different runtime objects. Additional programs below must include
their matching x86_64 runtime libraries and data in the *guest* image; do not
use the host's live package database or copy its login configuration.

| Selection | Required executable/fixture | What the workload checks |
| --- | --- | --- |
| `tcc` | Existing tcc payload and `thekernel-compiler-smoke` | Native musl static compile/link, invalid-source rejection, computed output and child exit |
| `glibc` | Existing glibc (or gcc) payload and `thekernel-glibc-smoke` | Genuine `PT_INTERP`/dynamic libc and nonzero interpreter base, then a successful child run |
| `gcc-make` | Existing gcc payload plus GNU make at `/usr/bin/make` | Two translation units compiled and linked through make, then a computed result of 140 |
| `python` | `/usr/bin/python3` with its standard library and extension modules | File fsync/rename/read/unlink, child stdout and exit status, simultaneous workers, and TCP loopback round-trip |
| `sqlite` | Official SQLite `speedtest1` and matching `sqlite3` in `/usr/bin`; build speedtest1 with verification hashes enabled | On-disk main workload, equal nonempty result hashes on both VMs, and integrity check, not speed |
| `postgresql` | PostgreSQL 18 `initdb`, `postgres`, `pg_ctl`, `pgbench`, `psql` under `/opt/thekernel-app-assets/postgresql/bin`; preserve the distribution's share/library files and layout | Fresh non-root cluster using peer authentication on a private Unix socket, scale-1 pgbench initialization, 20 committed transactions/no failures and verified table counts |
| `nginx` | `/usr/sbin/nginx` and `/usr/bin/curl` | Real worker using a private server config, localhost TCP HTTP 200 with exact body fetched by curl, graceful shutdown |
| `apk` | `/opt/thekernel-app-assets/apk/{apk.static,keys/,alpine-baselayout-data-3.7.2-r1.apk}` | Alpine v3.24 x86_64 package and matching official public signing keys; verifies then installs in a new offline package DB and reads installed content |
| `git` | `/usr/bin/git` with its local upload-pack/pack support | Local init, add, commit, and clone through the transfer path, verifying the checkout and its history |
| `podman` | Existing containers payload (including `/opt/thekernel-containers-podman.sh`, Alpine OCI tar and restored `newuidmap`/`newgidmap` file caps) | Actual UID 1000 caller, delegated cgroup v2, rootless overlay OCI runtime, exact offline `hello` and clean container removal |

Keep UID/GID 1000 available for the existing `tkcontainer` account. The
PostgreSQL and nginx workloads use `tkpostgres` (1001) and `tknginx` (1002)
respectively. Workloads use a fresh directory on guest ext4 (except auxiliary
Podman logs) and no host binds. Network requests are guest-local; apk uses an
empty repository list and verifies its signed fixture without allowing
untrusted packages, and Podman uses `--network=none --pull=never`.

The application oracle adds cgroup v2 memory and pids controllers, rootless
user and mount/PID/network namespaces, overlayfs, FUSE and seccomp over the
Linux ABI configuration. Its kernel cache and ESP are separate from the ABI
and performance lanes. To prepare it separately for `--linux-kernel`, run
`tools/build/build-linux-oracle.sh --apps`. An externally provided kernel
must enable the same facilities; the version string alone is not sufficient.
No kernel configuration fallback, rootful override, alternative storage driver
or skipped check earns a pass.

## Separate paired Weston + MiniBrowser smoke

Prepare a private copy of a `q35-software-desktop` image containing real
Weston and WebKitGTK 4.1 MiniBrowser, not the shell rootfs above:

```sh
state=${THEKERNEL_STATE_DIR:-"$HOME/.cache/thekernel-targets"}
export THEKERNEL_STATE_DIR="$state"
desktop="$state/desktop-browser"
tools/build/prepare-desktop-browser-rootfs.py \
    --source "$desktop_source_image" --output "$desktop/rootfs.ext4"
./tools/thekernel.py test --suite graphics --flavor q35-software-desktop \
    --graphics-profile headless --accel kvm --smp 4 --memory 4G --timeout 600 \
    --rootfs "$desktop/rootfs.ext4" --linux-kernel "$linux_bzimage" \
    --screenshot "$desktop/browser.ppm" --workdir "$desktop/runs"
```

Preparation requires reflink-capable storage and a new output path. The source
image is not written. The two runs use separate writable copies of the same
prepared image, real Q35 VirtIO scanout, Weston DRM with seatd and Pixman, and
the desktop's sandbox-enabled Wayland launcher. The private rootfs supplies
the browser's disposable home; no persistent home disk or audio device is
required. The Linux kernel must support DRM/VirtIO, namespaces and the browser
sandbox facilities.

Each guest must execute the loopback page's layout and JavaScript proof, then
show the resulting page color in an 800×600 QMP screendump from the live
browser. `browser.ppm` and `browser-linux.ppm` are the two independently
checked scanouts. The host intentionally stops each disposable guest after the
pixel check, so this does not establish clean guest shutdown. When permitted,
`--accel tcg --run-cpus 1` is a correctness diagnostic, not KVM acceptance or
a performance measurement.

### Manual single-desktop smoke

Use a prepared `q35-software-desktop` rootfs, not the shell rootfs above. New desktop images install the script as
`/usr/local/bin/thekernel-minibrowser-smoke.py`. For an older rootfs, copy it to a dedicated image under the normal cache
first and use `debugfs -w -R 'write tests/guest/apps/minibrowser-smoke.py
/usr/local/bin/thekernel-minibrowser-smoke.py' IMAGE` on the copy (the command
inside the quotes runs on one line). Run the normal desktop with a new,
disposable home disk:

```sh
./tools/thekernel.py run-gui --build --accel kvm --rootfs "$desktop_smoke_rootfs" \
    --home-disk "$desktop_smoke_home"
```

In its Weston terminal, as the unprivileged desktop user:

```sh
/usr/bin/python3 -IB /usr/local/bin/thekernel-minibrowser-smoke.py
```

Success is `THEKERNEL_MINIBROWSER_SMOKE_OK`: the sandbox-enabled production
Wayland launcher fetched the guest-local HTTP page and returned a JavaScript
proof after layout and animation callbacks. The manual mode is not a
screenshot/pixel oracle or a two-kernel result. Shut down from the
Weston panel and remove the disposable home image after the VM has exited.

## Optional performance lanes

`bench --suite apps` and the `app-sqlite`, `app-postgresql`, `app-nginx`,
`app-c-build` selectors use these same real tools through the separately
staged `benchmark.py`. They do not run acceptance `workload.sh` as a timer and
do not extend legacy benchmark `all`. See `docs/benchmarks.md` for timed
regions, input scaling and validation. Prepare a new image or disposable
copy; never update an image while acceptance or benchmarks are using it.
