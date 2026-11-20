#!/usr/bin/env python3
"""Run the existing sandboxed launcher in a live, disposable Weston desktop."""

from http.server import BaseHTTPRequestHandler, HTTPServer
import os
from pathlib import Path
import pwd
import signal
import stat
import subprocess
import sys
import time


LAUNCHER = "/usr/local/bin/thekernel-desktop-app"
BROWSER = "/usr/bin/MiniBrowser"
FRAME = "THEKERNEL_MINIBROWSER_FRAME_READY wayland=weston http=localhost javascript=140"
PHASES = ("script", "animation", "layout", "layout-mismatch")
PAGE = b"""<!doctype html>
<meta charset="utf-8">
<title>TheKernel MiniBrowser smoke</title>
<style>#box { width: 120px; height: 80px; background: rgb(35, 135, 85); }</style>
<div id="box"></div>
<p id="result">Waiting for JavaScript</p>
<script>
const report = phase => { fetch("/phase/" + phase, {cache: "no-store"}).catch(() => {}); };
report("script");
requestAnimationFrame(() => requestAnimationFrame(async () => {
    report("animation");
    const box = document.getElementById("box");
    if (box.offsetWidth !== 120 || box.offsetHeight !== 80 ||
        getComputedStyle(box).backgroundColor !== "rgb(35, 135, 85)") {
        report("layout-mismatch");
        return;
    }
    report("layout");
    let sum = 0;
    for (let i = 1; i <= 7; ++i) sum += i * i;
    const response = await fetch("/proof/" + sum, {cache: "no-store"});
    if (response.status === 204) {
        document.documentElement.style.backgroundColor = "rgb(20, 173, 105)";
        document.getElementById("result").textContent = "Verified: " + sum;
    }
}));
</script>
"""


class Request(BaseHTTPRequestHandler):
    timeout = 2

    def do_GET(self):
        body = b""
        if self.path == "/smoke":
            self.server.page_requested = True
            body = PAGE
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=utf-8")
        elif self.path == "/proof/140" and self.server.page_requested:
            self.server.proved = True
            self.send_response(204)
        elif (self.server.page_requested and self.path.startswith("/phase/")
              and self.path.removeprefix("/phase/") in PHASES):
            self.server.phases.add(self.path.removeprefix("/phase/"))
            self.send_response(204)
        else:
            self.send_response(404)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        if body:
            self.wfile.write(body)

    def log_message(self, _format, *_args):
        pass


class Fixture(HTTPServer):
    def __init__(self):
        super().__init__(("127.0.0.1", 0), Request)
        self.page_requested = False
        self.proved = False
        self.phases = set()
        self.timeout = 0.25

    def diagnosis(self):
        return f"page={self.page_requested} phases={','.join(sorted(self.phases)) or 'none'}"


def stop_browser(browser):
    # The waitid observations above leave the leader unreaped. Keep its PID
    # reserved until the private group has received both signals: WebKit
    # helpers may outlive the launcher or ignore its first shutdown signal.
    for sig in (signal.SIGTERM, signal.SIGKILL):
        try:
            os.killpg(browser.pid, sig)
        except ProcessLookupError:
            pass
        if sig == signal.SIGTERM:
            time.sleep(0.25)
    browser.wait(timeout=5)


def launcher_exit(browser):
    status = os.waitid(os.P_PID, browser.pid, os.WEXITED | os.WNOHANG | os.WNOWAIT)
    if status is None:
        return None
    return f"code={status.si_code} status={status.si_status}"


def smoke(hold_frame=False):
    uid = pwd.getpwnam("weston").pw_uid
    if not uid or os.getuid() != uid or os.geteuid() != uid:
        raise RuntimeError("run from the unprivileged weston user's desktop")
    for command in (LAUNCHER, BROWSER, "/usr/bin/dbus-run-session"):
        if not os.access(command, os.X_OK):
            raise RuntimeError(f"missing or non-executable: {command}")
    wayland = Path(f"/run/user/{uid}/wayland-0")
    if not wayland.exists() or not stat.S_ISSOCK(wayland.stat().st_mode):
        raise RuntimeError(f"Weston socket is not available: {wayland}")

    # Do not inherit proxy settings or flags that can disable WebKit's sandbox.
    environment = {"PATH": "/usr/sbin:/usr/bin:/sbin:/bin", "LANG": "C.UTF-8"}
    with Fixture() as fixture:
        address = f"http://127.0.0.1:{fixture.server_port}/smoke"
        geometry = ["--geometry=800x600"] if hold_frame else []
        browser = subprocess.Popen([LAUNCHER, "browser", *geometry, address], env=environment,
                                   stdin=subprocess.DEVNULL, start_new_session=True)
        try:
            deadline = time.monotonic() + 60
            while not fixture.proved and time.monotonic() < deadline:
                if (exit_status := launcher_exit(browser)) is not None:
                    raise RuntimeError(
                        f"desktop launcher exited before proof ({exit_status} {fixture.diagnosis()})"
                    )
                fixture.handle_request()
            exit_status = launcher_exit(browser)
            if not fixture.proved or exit_status is not None:
                raise RuntimeError(
                    f"no live MiniBrowser JavaScript proof ({fixture.diagnosis()} exit={exit_status})"
                )
            if hold_frame:
                # Wayland presentation can lag the proof request. The host
                # checks scanout before it stops either disposable guest.
                print(FRAME, flush=True)
                deadline = time.monotonic() + 90
                while time.monotonic() < deadline:
                    if (exit_status := launcher_exit(browser)) is not None:
                        raise RuntimeError(f"browser exited before frame capture ({exit_status})")
                    fixture.handle_request()
                raise RuntimeError("live browser frame capture deadline expired")
        finally:
            stop_browser(browser)

    print("THEKERNEL_MINIBROWSER_SMOKE_OK wayland=weston http=localhost javascript=140", flush=True)


if __name__ == "__main__":
    try:
        if sys.argv[1:] not in ([], ["--hold-frame"]):
            raise RuntimeError("usage: minibrowser-smoke.py [--hold-frame]")
        smoke(hold_frame=bool(sys.argv[1:]))
    except (KeyError, OSError, RuntimeError, subprocess.TimeoutExpired) as error:
        print(f"THEKERNEL_MINIBROWSER_SMOKE_FAIL {error}", file=sys.stderr)
        sys.exit(1)
