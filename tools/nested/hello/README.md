# Nested QEMU boot probe

This freestanding x86_64 payload isolates instruction emulation and serial
output from the cost of booting a Linux guest. The Multiboot v1 entry is
ELF32; the stub enters long mode and runs the embedded ELF64 payload.
It needs no disk or firmware image.

From the repository root in the development environment:

```sh
out="$HOME/.cache/thekernel-targets/guest-toolchain/nested-hello"
tools/nested/hello/build.sh "$out"
timeout 30 qemu-system-x86_64 -machine pc -accel tcg -m 128M -smp 1 \
  -display none -serial stdio -device isa-debug-exit -kernel "$out/hello.elf"
```

Expect `INNER_HELLO_OK` on the serial console and **exit status 33** from
`isa-debug-exit`. Omitting the device can leave the CPU halted until timeout.
With `HELLO_ACPI_SHUTDOWN=1` the builder instead produces `hello-acpi.elf`
and the guest uses ACPI power-off (status 0).

Running this on the host checks the artifact, not nested emulation. To
exercise the emulator inside TheKernel, use
`make test SUITE=guest RUN_ARGS="--toolchain nested"`.
