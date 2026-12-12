# Graphics: choose the observable

A boot message, a rendered frame and a working application require
different tests. Use the least expensive one that can answer the question.

## Did the firmware console draw the boot log?

Inside the [development shell](build-workflow.md):

```sh
state="$HOME/.cache/thekernel-targets"
./tools/thekernel.py test --suite fbcon --accel tcg \
    --graphics-profile firmware-fb --screenshot "$state/console.ppm"
```

The system profile boots without serial or a VirtIO GPU. The runner checks
glyphs in a QMP screenshot. This is not a Weston test or a complete KTAP
run. The test uses TCG to keep the target lines on screen during capture.

## Can Weston render a software frame?

Run `make verify TIER=full` for the daily checks plus a Buildroot seatd
image and Pixman test. To repeat just the rendering step after that image
has been built, run inside the same development environment:

```sh
state="$HOME/.cache/thekernel-targets"
./tools/thekernel.py test --suite graphics --accel tcg \
    --flavor q35-graphics-seatd --graphics-profile headless \
    --rootfs "$state/verify-graphics/seatd/images/rootfs.ext2" \
    --screenshot "$state/verify-graphics/repeat.ppm"
```

The flavor describes guest contents; the graphics profile controls the
emulated machine. A socket-ready marker in a headless ABI smoke test
does not establish that a frame was rendered. The [graphics runner](../tools/product_graphics.py)
defines each check. Neither software test measures GPU acceleration.

## Use the desktop

```sh
make run-gui RUN_ARGS=--build
make run-gui
```

The first command builds a separate desktop rootfs, including WebKit.
Expect a longer build than the shell. The second reuses it. The default
interactive profile expects KVM, a usable display, a render device and
host audio. For software rendering use
`make run-gui RUN_ARGS="--graphics-profile interactive"`; this still
requires a working window system. Use the panel shutdown action to flush
pending writes.

The rootfs and home disk are different files. By default the latter is
`$HOME/.local/share/thekernel/desktop/home.ext4` under the executing
user's home (or under `XDG_DATA_HOME`). In Compose this is normally in
the persistent home volume. `--home-disk` selects a different disk.
Do not share a writable disk between live guests.

For the paired MiniBrowser workload use the [application instructions](../tests/guest/apps/README.md).
It needs a prepared image and a matching Linux guest. An interactive
desktop boot alone does not run that workload.
