#!/usr/bin/env python3
"""Remove the stock runner's single slirp/device pair, fail on topology drift."""
import os
import sys

args = sys.argv[1:]
if '-drive' in args:
    for expected in (('-device', 'virtio-net-pci,netdev=net0'), ('-netdev', 'user,id=net0')):
        locations = [i for i in range(len(args) - 1) if tuple(args[i:i + 2]) == expected]
        if len(locations) != 1:
            sys.exit('unexpected QEMU network arguments; no guest launched')
        idx = locations[0]
        del args[idx:idx + 2]
    if any(x in args for x in ('-net', '-netdev', '-nic')):
        sys.exit('unexpected additional QEMU networking; no guest launched')
    args += ['-nic', 'none']
os.execvp('qemu-system-x86_64', ['qemu-system-x86_64', *args])
