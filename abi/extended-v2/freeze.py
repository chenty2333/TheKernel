"""Create the first write-once generation and compiler transcript for a v2 revision.

Invoke once under the branch worktree timing guard. Copy the guard's actual
accept receipt next to 'probe' only after the guarded command has returned.
"""
import argparse
from pathlib import Path
import os
import subprocess
import sys
from generate import generate, HERE

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("v1",type=Path)
    parser.add_argument("controls",type=Path)
    parser.add_argument("revision",type=Path)
    parser.add_argument("--musl-specs",required=True,type=Path)
    args=parser.parse_args()
    if os.getenv("ROUND4_GUARD_PID") != str(os.getppid()):
        parser.error("invoke under the active worktree guard")
    out=args.revision.resolve()
    if out.parent != Path.home() / "Documents/TheKernel/abi-results/extended-v2":
        parser.error("specify a fresh named revision in the permanent results directory")
    if not (args.controls.parent/".accepted").is_file():
        parser.error("missing original control build acceptance")
    out.mkdir(parents=True,exist_ok=False)
    freeze=out/"freeze"
    generate(args.v1,freeze)
    for log,src,exe in (("compile","errno-standalone.c","probe"),
                        ("compile-controls","errno-controls.c","errno-controls")):
        with (out/(log+".stdout")).open("xb") as so,(out/(log+".stderr")).open("xb") as se:
            rc=subprocess.run(["gcc","-specs="+str(args.musl_specs.resolve()),"-Wall","-Wextra","-Werror",
                               "-std=c11","-O2","-static",str(freeze/src),"-o",str(freeze/exe)],
                              stdout=so,stderr=se).returncode
        (out/(log+".exit")).write_text(f"{rc}\n")
        if rc: return rc
    for f in freeze.iterdir(): f.chmod(0o500 if f.name in ("probe","errno-controls") else 0o400)
    (out/"source-commit").write_bytes(subprocess.check_output(["git","-C",HERE,"rev-parse","HEAD"]))
    return 0
if __name__=="__main__":
    sys.exit(main())
