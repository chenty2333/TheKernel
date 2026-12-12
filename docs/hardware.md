# Machine profiles and hardware evidence

`--platform` selects a configuration and a compile-time CPU limit. It
does not change QEMU into a model of another machine.

| Profile | Configuration | Use |
| --- | --- | --- |
| `q35-uefi` | [q35](../config/x86_64/q35-uefi.toml), four slots | Default QEMU boot, guest tests and Linux comparisons |
| `n305` | [N305](../config/x86_64/n305.toml), eight slots | Experimental Intel Core i3-N305 board bring-up |

```sh
make build RUN_ARGS="--platform n305 --profile shell"
```

This builds an image, not a device test. The shell profile is useful
for observing a prompt. The system profile expects a test harness.
`verify --tier hardware` runs **KVM** guests, not the N305.

## Before changing a board assumption

Use a capture from the actual machine. The [capture image builder](../tools/hardware/n305-capture-image.sh)
produces a file; it does not install it onto a device. For a previously
captured **directory**, use:

```sh
python3 tools/ci/hw_facts_bundle.py "$bundle" --require ecam --require graphics
```

Check the ACPI MCFG table against enumerated bus ranges and the captured
`/proc/iomem` before changing an ECAM fallback or adding an MMIO range.
Keep firmware tables, physical memory layout and observed PCI IDs tied to
the same machine. A missing probe result is unknown, not a zero value.
Do not commit hardware captures or machine-specific identifiers.

## What a test establishes

- A hosted test exercises parsing, policy or register access against its
  fixture. It cannot demonstrate that the controller delivered an interrupt.
- An emulated device can exercise its supported paths. A successful boot
  without the device can establish only that the absent-device path works.
- A board boot needs an observation from that board. The [screen capture
  helper](../tools/hardware/n305-screen-capture.sh) and [DUT gate](../tools/ci/dut_gate.py)
  distinguish an image being prepared from an observed run. A visible
  prompt says nothing about networking, persistent storage or suspend.

Historical per-driver bring-up notes can be located through [Git history](README.md).
Use the current driver's source, tests and notice for the implementation
and translation boundaries.
