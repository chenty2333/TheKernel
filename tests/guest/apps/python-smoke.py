#!/usr/bin/env python3
"""Run CPython file, process, thread, and IPv4 socket operations."""

from concurrent.futures import ThreadPoolExecutor
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import threading


def check(condition, message):
    if not condition:
        raise RuntimeError(message)


def record(value):
    print(f"THEKERNEL_APP_CHECK python {value}", flush=True)


def files():
    with tempfile.TemporaryDirectory(dir=".") as directory:
        before = Path(directory) / "before"
        after = Path(directory) / "after"
        payload = bytes(range(256)) * 17
        with before.open("xb") as handle:
            handle.write(payload)
            handle.flush()
            os.fsync(handle.fileno())
        before.rename(after)
        check(after.read_bytes() == payload and not before.exists(), "file rename/readback")
        after.unlink()
        check(not after.exists(), "file unlink")
    record("files=round-trip")


def process():
    child = subprocess.run(
        [sys.executable, "-IB", "-c", "import sys; print(sum(range(10))); sys.exit(42)"],
        check=False, capture_output=True, timeout=10,
    )
    check(child.returncode == 42 and child.stdout == b"45\n" and not child.stderr,
          f"child result: {child!r}")
    record("process=42")


def threads():
    barrier = threading.Barrier(3, timeout=10)

    def worker(start, end):
        barrier.wait()
        return sum(i * i for i in range(start, end))

    with ThreadPoolExecutor(max_workers=2) as pool:
        one = pool.submit(worker, 1, 4)
        two = pool.submit(worker, 4, 8)
        barrier.wait()
        check(one.result(timeout=10) + two.result(timeout=10) == 140, "worker results")
    record("threads=140")


def tcp():
    request, reply = b"python-socket-request", b"python-socket-reply"

    def client(address):
        with socket.create_connection(address, timeout=10) as peer:
            peer.sendall(request)
            peer.shutdown(socket.SHUT_WR)
            with peer.makefile("rb") as stream:
                check(stream.read(len(reply) + 1) == reply, "TCP client received wrong bytes")

    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as listener:
        listener.settimeout(10)
        listener.bind(("127.0.0.1", 0))
        listener.listen(1)
        with ThreadPoolExecutor(max_workers=1) as pool:
            done = pool.submit(client, listener.getsockname())
            conn, peer = listener.accept()
            with conn:
                check(peer[0] == "127.0.0.1", "TCP peer not on loopback")
                conn.settimeout(10)
                with conn.makefile("rb") as stream:
                    check(stream.read(len(request) + 1) == request, "TCP server received wrong bytes")
                conn.sendall(reply)
            done.result(timeout=10)
    record("tcp=round-trip")


if __name__ == "__main__":
    files()
    process()
    threads()
    tcp()
