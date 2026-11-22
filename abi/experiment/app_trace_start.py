"""Trace-only CPython entry marker for the unchanged frozen workload."""
import errno
import os
import sys

PROGRAM = "/opt/round4-app-judge/workload.py"
CASE = sys.argv[1]
FUNCTION = CASE.replace("-", "_")
MARK = ("TK_APP_BODY:" + CASE).encode("ascii")


def profile(frame, event, _):
    if (event == "call" and frame.f_code.co_filename == PROGRAM
            and frame.f_code.co_name == FUNCTION):
        sys.setprofile(None)
        # The parent observes the entry/return of this marker. The invalid
        # descriptor lets it leave both app outputs and fd allocation alone.
        try:
            os.write(-1, MARK)
        except OSError as exc:
            if exc.errno != errno.EBADF:
                raise


with open(PROGRAM, "rb") as source:
    code = compile(source.read(), PROGRAM, "exec")
sys.argv[:] = [PROGRAM, CASE]
namespace = {"__name__": "__main__", "__file__": PROGRAM, "__package__": None,
             "__spec__": None, "__cached__": None, "__loader__": None}
sys.setprofile(profile)
try:
    exec(code, namespace)
except Exception as error:
    # Use the ordinary interpreter renderer for the original script's
    # exception, excluding only this instrumentation frame.
    # CPython 3.14 renders the traceback on the exception object, not
    # just the explicit hook argument. Strip exactly the shim frame.
    error.__traceback__ = error.__traceback__.tb_next
    sys.excepthook(type(error), error, error.__traceback__)
    raise SystemExit(1) from None
