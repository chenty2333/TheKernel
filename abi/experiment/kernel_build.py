"""Fixed Q35 1 GiB build action shared by both sealed experiment arms."""

KERNEL_ELF = "/cache/target/x86_64-unknown-none/release/thekernel"
BUILD_COMPLETE = "sealed-1g-kernel-built"

# The release build can report megabytes of pre-existing warnings. Keep its
# unabridged output in the action's ephemeral /tmp, not the wire or the lane
# cache. A fixed tail preserves diagnostics if compilation/linking fails.
BUILD_COMMAND = r"""
set -eu
test -f "$CARGO_HOME/config.toml"
export AX_CONFIG_PATH=/cache/dry-kernel-config/config.toml
export AX_LINKER_SCRIPT_OUTPUT=/cache/dry-kernel-config/kernel.lds
if test ! -e "$AX_CONFIG_PATH"; then
    mkdir -p /cache/dry-kernel-config
    axconfig-gen config/kernel.toml config/x86_64/q35-uefi.toml \
        -w 'arch="x86_64"' -w plat.max-cpu-num=4 -w plat.phys-memory-size=1073741824 \
        -o "$AX_CONFIG_PATH"
fi
export AX_ARCH=x86_64 AX_PLATFORM=x86-pc AX_MODE=release AX_LOG=info
export AX_BACKTRACE=n DWARF=n AX_START_BANNER=n AX_TARGET=x86_64-unknown-none
export AX_IP=10.0.2.15 AX_GW=10.0.2.2 SMOLTCP_IFACE_MAX_ADDR_COUNT=4
export CARGO_INCREMENTAL=0 LIBCLANG_PATH=/usr/lib64
export RUSTFLAGS="--cfg aes_force_soft -C link-arg=-T$AX_LINKER_SCRIPT_OUTPUT -C link-arg=-no-pie -C link-arg=-z -C link-arg=nostart-stop-gc -C force-frame-pointers"
cargo build --locked --offline --package tk-kernel --bin thekernel \
    --target x86_64-unknown-none --release \
    --features x86-product,nvme,ahci,sdhci,e1000,intel-hda,watchdog-itco,boot-shell \
    >/tmp/kernel-build.log 2>&1 || {
        status=$?
        tail -c 24000 /tmp/kernel-build.log
        exit "$status"
    }
test -s """ + KERNEL_ELF + r"""
printf '%s\n' """ + BUILD_COMPLETE
