"""Derive a new numbered-assertion readout from admitted, original raw data."""

import argparse
import json
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
from run_reviewed import MARKER, observations


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument('manifest', type=Path)
    cli.add_argument('lanes', nargs='+', type=Path)
    args = cli.parse_args()
    manifest = args.manifest.read_bytes()
    cases = json.loads(manifest)['cases']
    for path in args.lanes:
        inputs = json.loads((path / 'inputs.json').read_text())
        if ((path / '.accepted').read_text() != MARKER or (path / 'guard.exit').read_text() != '0\n'
                or Path(inputs['plan']).read_bytes() != manifest):
            raise ValueError(f'unaccepted lane or different invocation list: {path}')
        trace = (path / 'console.log').read_text(errors='replace').replace('\r', '')
        observations(path, cases, trace, 'observations-numbered.tsv')


if __name__ == '__main__':
    main()
