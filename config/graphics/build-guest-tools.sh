#!/bin/sh
# Install the guest-side DRM and evdev UAPI probes into every graphics image.
# Probes are discovered from tests/guest/graphics/*.c; the case table carries
# the libdrm include and the thekernel- prefixed guest install names.
set -eu

target=${1:?Buildroot target directory is required}
source_dir=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
compiler=$HOST_DIR/bin/x86_64-buildroot-linux-gnu-gcc

[ -x "$compiler" ]
install -d -m 0755 "$target/usr/local/bin" "$target/etc/thekernel"
# Graphics device oracles also run under the canonical boot-shell profile.
install -m 0755 "$source_dir/tests/guest/shell-init.sh" \
    "$target/etc/thekernel/shell-init.sh"

installed=
for source in "$source_dir/tests/guest/graphics/"*.c; do
    name=${source##*/}
    name=${name%.c}
    cflags=
    output=$name
    libraries=
    case "$name" in
        intel-mesa-smoke)
            cflags=-I$STAGING_DIR/usr/include/libdrm
            libraries="-lgbm -lEGL -lGLESv2 -ldl"
            ;;
        intel-vulkan-smoke)
            libraries="-lvulkan -ldl"
            ;;
        intel-va-driver-load)
            libraries="-ldl"
            ;;
        drm-uapi-oracle)
            cflags=-I$STAGING_DIR/usr/include/libdrm
            ;;
        device-lease-probe)
            cflags=-I$STAGING_DIR/usr/include/libdrm
            output=thekernel-device-lease-probe
            ;;
    esac
    "$compiler" -O2 -std=c11 -Wall -Wextra -Werror $cflags \
      "$source" $libraries \
      -o "$target/usr/local/bin/$output"
    installed="$installed $target/usr/local/bin/$output"
done
[ -n "$installed" ] || { echo "no graphics probe sources found" >&2; exit 1; }
# Q35 renderer routing uses the VirtGPU capset query even in the Venus-only
# image, which does not build the Gallium GL client below.
"$compiler" -O2 -std=c11 -Wall -Wextra -Werror \
    -I"$STAGING_DIR/usr/include/libdrm" \
    "$source_dir/config/graphics/q35-virgl-render-oracle.c" \
    -o "$target/usr/local/bin/q35-virgl-render-oracle"
installed="$installed $target/usr/local/bin/q35-virgl-render-oracle"
# The acceptance client is also part of normal shell-rootfs tool discovery.
# Build that same canonical source into the graphics image's established path;
# it remains inert unless the user passes an explicit execute mode and DRM node.
"$compiler" -O2 -std=c11 -Wall -Wextra -Werror \
    -I"$STAGING_DIR/usr/include/libdrm" \
    "$source_dir/tests/guest/tools/intel-bcs-smoke.c" \
    -o "$target/usr/local/bin/intel-bcs-smoke"
installed="$installed $target/usr/local/bin/intel-bcs-smoke"
# Intentional word splitting: each installed path is space-joined above.
# shellcheck disable=SC2086
chmod 0755 $installed

# The interactive desktop lets its unprivileged user request a normal init
# shutdown. The desktop permission table grants only this fixed helper setuid.
if grep -qx q35-software-desktop "$target/etc/thekernel-graphics-flavor"; then
    install -D -m 0755 "$source_dir/tests/guest/apps/minibrowser-smoke.py" \
        "$target/usr/local/bin/thekernel-minibrowser-smoke.py"
    "$compiler" -O2 -std=c11 -Wall -Wextra -Werror \
        "$source_dir/config/graphics/desktop-poweroff.c" \
        -o "$target/usr/local/bin/thekernel-desktop-poweroff"
    chmod 0755 "$target/usr/local/bin/thekernel-desktop-poweroff"
fi
