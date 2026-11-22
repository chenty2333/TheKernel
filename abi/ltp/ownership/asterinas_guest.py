"""Ownership profile over the approved Asterinas read-only input transport."""
from pathlib import Path
import sys

RUNTIME = Path(__file__).resolve().parent
sys.path.insert(0, str(RUNTIME))

import asterinas_tools
import ownership_guest

if __name__ == '__main__':
    try:
        mode, profile = Path(__file__).with_name('ownership-mode').read_text().split()
        if mode not in ('preflight', 'cases'):
            raise ValueError('invalid ownership mode')
        ownership_guest.busybox = asterinas_tools.tools
        ownership_guest.main(profile, preflight_only=(mode == 'preflight'))
    except Exception as error:
        print(f'LTP_REVIEWED_SETUP_BLOCKED {str(error)[:768]}', file=sys.stderr, flush=True)
        sys.exit(2)
