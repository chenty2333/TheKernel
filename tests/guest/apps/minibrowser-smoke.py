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
PAGE = b"""<!doctype html>
<meta charset="utf-8">
<title>TheKernel MiniBrowser smoke</title>
<style>#box { width: 120px; height: 80px; background: rgb(35, 135, 85); }</style>
<div id="box"></div>
<p id="result">Waiting for JavaScript</p>
<script>
requestAnimationFrame(() => requestAnimationFrame(async () => {
    const box = document.getElementById("box");
    if (box.offsetWidth !== 120 || box.offsetHeight !== 80 ||
        getComputedStyle(box).backgroundColor !== "rgb(35, 135, 85)") return;
    let sum = 0;
    for (let i = 1; i <= 7; ++i) sum += i * i;
    const response = await fetch("/proof/" + sum, {cache: "no-store"});
    if (response.status === 204) document.getElementById("result").textContent = "Verified: " + sum;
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
        self.timeout = 0.25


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


def launcher_exited(browser):
    return os.waitid(os.P_PID, browser.pid, os.WEXITED | os.WNOHANG | os.WNOWAIT) is not None


def smoke():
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
        browser = subprocess.Popen([LAUNCHER, "browser", address], env=environment,
                                   stdin=subprocess.DEVNULL, start_new_session=True)
        try:
            deadline = time.monotonic() + 60
            while not fixture.proved and time.monotonic() < deadline:
                if launcher_exited(browser):
                    raise RuntimeError("desktop launcher exited before proof")
                fixture.handle_request()
            if not fixture.proved or launcher_exited(browser):
                raise RuntimeError(f"no live MiniBrowser JavaScript proof (page={fixture.page_requested})")
        finally:
            stop_browser(browser)

    print("THEKERNEL_MINIBROWSER_SMOKE_OK wayland=weston http=localhost javascript=140", flush=True)


if __name__ == "__main__":
    try:
        smoke()
    except (KeyError, OSError, RuntimeError, subprocess.TimeoutExpired) as error:
        print(f"THEKERNEL_MINIBROWSER_SMOKE_FAIL {error}", file=sys.stderr)
        sys.exit(1)
