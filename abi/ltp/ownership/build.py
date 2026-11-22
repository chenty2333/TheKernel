"""Keep the reviewed native LTP builder, using only the offline QEMU topology."""

from dataclasses import replace
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
import build_reviewed as common


def main():
    guest_config = common.guest_config

    def offline(*args, **kwargs):
        return replace(guest_config(*args, **kwargs), qemu_binary=str(HERE / 'qemu-offline.py'))

    common.guest_config = offline
    common.main()


if __name__ == '__main__':
    main()
