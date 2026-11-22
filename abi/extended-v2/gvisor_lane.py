"""Capture the reference-calibrated, fixed ordinary corpus inside guest runsc."""
from pathlib import Path
import json
import tempfile
from run_lane import STATE, SPEC, logged, reference, preflight
from types import SimpleNamespace
import argparse
import sys

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("freeze",type=Path)
    p.add_argument("--capture-only", action="store_true",
                   help="validate complete transport and ledger, including explicit setup failures")
    p.add_argument("--attempt", type=int, default=1)
    a=p.parse_args()
    if ((a.capture_only and a.attempt < 2) or (not a.capture_only and a.attempt != 1)):
        p.error("use --capture-only --attempt N (N >= 2) for a fresh transport admission")
    frozen=preflight(SimpleNamespace(freeze=a.freeze))
    linux=frozen.parent/"linux-root"
    ref=reference()
    for identity in ("linux-root","linux-nobody"):
        lane=frozen.parent/identity
        if (not (lane/".accepted").is_file() or not ref.controls_passed(lane)
                or (lane/"calibrate.exit").read_text().strip()!="0"):
            raise ValueError(f"missing accepted Linux calibration: {identity}")
    release="gvisor-release-20261116.0"
    if a.capture_only:
        from partial import reference_data, target_data

        _, prereqs, _ = reference_data(frozen)
    suffix=f"-{a.attempt:02d}" if a.capture_only else ""
    out=frozen.parent/f"{release}{suffix}"
    out.mkdir(mode=0o700, exist_ok=False)
    with tempfile.TemporaryDirectory(dir=STATE/"round4/scratch", prefix="v2-runsc-") as tmp:
        ref.shell_guest(out,Path(tmp),"expanded","gvisor-file",fixture=frozen/"probe",
                        controls=frozen/"errno-controls")
    if not ref.controls_passed(out): raise ValueError("control failure; preserved, not scored")
    if a.capture_only:
        rows, missing = target_data(out, prereqs)
        with (out/"inputs.json").open("x") as file:
            json.dump({"freeze": str(frozen), "target": release, "mode": "capture-only"}, file)
            file.write("\n")
        print(f"complete capture: numeric={len(rows)} setup_unavailable={len(missing)}")
        return 0
    cmd=[sys.executable,"-B",SPEC/"compare.py","--registry",frozen/"registry.json",
         "--linux-exit",(linux/"exit").read_text().strip(),"--target-exit",(out/"exit").read_text().strip()]
    profile=SPEC/"profiles/gvisor-release-20261116.0.json"
    for name,extra in (("raw",[]),("profiled",["--profile-file",profile,"--target-profile",
                                                json.loads(profile.read_text())["profile"]])):
        rc=logged(out,name,[*cmd,*extra,linux/"stdout",out/"stdout"])
        if rc not in (0,1,3): raise ValueError(f"incomplete {name} readout, rc={rc}")
    return 0
if __name__=="__main__":
    try: sys.exit(main())
    except (OSError,ValueError,RuntimeError) as e: sys.exit(str(e))
