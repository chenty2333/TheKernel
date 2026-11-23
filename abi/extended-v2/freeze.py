"""Create the first write-once generation and compiler transcript for a v2 revision.

Invoke once under the branch worktree timing guard. Copy the guard's actual
accept receipt next to 'probe' only after the guarded command has returned.
"""
import argparse
from pathlib import Path
import os
import subprocess
import sys
from generate import generate, HERE, oracle


def verify_control_source(binary):
    """Check the original control source, not just the existence of its build."""
    if (binary.is_symlink() or not binary.is_file()
            or (binary.parent/".accepted").read_bytes() != b"completed without a detected overlap\n"
            or (binary.parent/"errno-controls.c").read_bytes() != oracle.generate_controls().encode()):
        raise ValueError("control functions differ from the accepted original build")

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
    try:
        verify_control_source(args.controls)
    except (OSError, ValueError) as error:
        parser.error(str(error))
    repo = HERE.parent.parent
    revision = subprocess.check_output(["git","-C",repo,"rev-parse","HEAD"]).decode().strip()
    inputs = ["abi/extended-v2", "abi/linux-x86_64", "abi/diagnostic"]
    def verify_inputs():
        if (subprocess.run(["git","-C",repo,"diff","--quiet",revision,"--",*inputs]).returncode
                or subprocess.check_output(["git","-C",repo,"ls-files","--others","--exclude-standard",
                                            "--",*inputs])):
            raise ValueError("commit the frozen generator and models before collecting")
    verify_inputs()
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
    verify_inputs()
    (out/"source-commit").write_text(revision+"\n")
    return 0
if __name__=="__main__":
    sys.exit(main())
