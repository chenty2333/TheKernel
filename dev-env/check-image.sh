#!/usr/bin/env bash
set -euo pipefail

expect_cmd() {
    command -v "$1" >/dev/null 2>&1 || {
        printf 'missing required command: %s\n' "$1" >&2
        exit 1
    }
}

QEMU_EXPECTED_VERSION="${THEKERNEL_QEMU_VERSION:-11.1.2}"
for cmd in \
    bc bison flex cpio patch \
    python3 pkg-config \
    ip unshare \
    qemu-system-x86_64 \
    mke2fs debugfs fakeroot truncate mkfs.vfat mkimage \
    parted mcopy mmd \
    x86_64-linux-gnu-gcc x86_64-linux-gnu-objcopy
do
    expect_cmd "$cmd"
done

pkg-config --exists libdrm

# Building the pinned Linux ABI oracles also requires ELF development
# headers for objtool; command checks alone cannot detect that package.
[[ -r /usr/include/libelf.h && -r /usr/include/gelf.h ]] \
    || { printf 'missing libelf development headers\n' >&2; exit 1; }
[[ -r /usr/include/openssl/bio.h ]] \
    || { printf 'missing OpenSSL development headers\n' >&2; exit 1; }

# GRUB tools ship under different names depending on the distro.
command -v grub-file >/dev/null 2>&1 || command -v grub2-file >/dev/null 2>&1 \
    || { printf 'missing grub-file/grub2-file\n' >&2; exit 1; }
command -v grub-mkstandalone >/dev/null 2>&1 \
    || command -v grub2-mkstandalone >/dev/null 2>&1 \
    || { printf 'missing grub-mkstandalone/grub2-mkstandalone\n' >&2; exit 1; }

qemu-system-x86_64 --version | grep -q "version ${QEMU_EXPECTED_VERSION}"
qemu-system-x86_64 -display help | grep -Fx 'egl-headless' >/dev/null
qemu-system-x86_64 -device help | grep -F 'name "virtio-gpu-gl-pci"' >/dev/null
qemu-system-x86_64 -device help | grep -F 'name "virtio-sound-pci"' >/dev/null
qemu-system-x86_64 -device virtio-gpu-gl-pci,help 2>&1 | grep -F 'venus=' >/dev/null
qemu-system-x86_64 -device virtio-gpu-gl-pci,help 2>&1 | grep -F 'hostmem=' >/dev/null
# The KVM accelerator property is parsed before /dev/kvm is opened, so this
# also validates images built on hosts without KVM.  Reject only a missing
# property; inability to open KVM itself is a runtime capability, not an
# image defect.
kvm_probe=$(timeout 5 qemu-system-x86_64 -machine none -display none \
    -nodefaults -accel kvm,honor-guest-pat=on </dev/null 2>&1 || true)
if grep -F 'honor-guest-pat' <<< "$kvm_probe" | grep -Fq 'not found'; then
    printf '%s\n' 'KVM accelerator lacks honor-guest-pat' >&2
    exit 1
fi
qemu_audio_drivers=$(qemu-system-x86_64 -audiodev help)
for driver in pa none wav; do
    grep -Fx "$driver" <<< "$qemu_audio_drivers" >/dev/null
done

ovmf_code=
for candidate in \
    /usr/share/edk2/ovmf/OVMF_CODE.fd \
    /usr/share/edk2/ovmf/OVMF_CODE_4M.fd \
    /usr/share/OVMF/OVMF_CODE.fd
do
    if [[ -r "$candidate" ]]; then
        ovmf_code=$candidate
        break
    fi
done
[[ -n "$ovmf_code" ]] || {
    printf '%s\n' 'missing OVMF code image' >&2
    exit 1
}

ovmf_vars=
for candidate in \
    /usr/share/edk2/ovmf/OVMF_VARS.fd \
    /usr/share/edk2/ovmf/OVMF_VARS_4M.fd \
    /usr/share/OVMF/OVMF_VARS.fd
do
    if [[ -r "$candidate" ]]; then
        ovmf_vars=$candidate
        break
    fi
done
[[ -n "$ovmf_vars" ]] || {
    printf '%s\n' 'missing OVMF vars image' >&2
    exit 1
}

x86_64-linux-gnu-gcc -print-sysroot >/dev/null

printf 'TheKernel development image check: ok\n'
