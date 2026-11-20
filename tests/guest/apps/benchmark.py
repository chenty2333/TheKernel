#!/usr/bin/python3
"""Four real application lanes for the existing paired kernel benchmark runner.

Setup, verification and shutdown surround (not contaminate) the declared timed
region. SQLite's upstream verification and HTTP response checks intentionally
remain in their timed work. No service-wide CPU accounting is inferred.
"""
from __future__ import annotations

from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import ctypes
import http.client
import json
import math
import os
from pathlib import Path
import pwd
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time

SELECTIONS = {
    "apps": ("sqlite_speedtest1", "postgresql_pgbench", "nginx_http", "c_multifile_build"),
    "app-sqlite": ("sqlite_speedtest1",),
    "app-postgresql": ("postgresql_pgbench",),
    "app-nginx": ("nginx_http",),
    "app-c-build": ("c_multifile_build",),
}
PGBIN = Path("/opt/thekernel-app-assets/postgresql/bin")
HTTP_BODY = bytes((index * 37 + 11) % 251 for index in range(4096))


def signal_owned_group(process, sig):
    # Only Popen(start_new_session=True) handles belong here. Signal the group
    # even if its leader exited: make/nginx descendants may still be running.
    try:
        os.killpg(process.pid, sig)
    except ProcessLookupError:
        pass


@contextmanager
def owned_process(command, directory: Path, log: str, *, env=None):
    with (directory / log).open("wb") as output:
        process = subprocess.Popen(command, cwd=directory, env=env, stdout=output,
                                   stderr=subprocess.STDOUT, start_new_session=True)
        try:
            yield process
        finally:
            signal_owned_group(process, signal.SIGKILL)
            process.wait()


def run_command(command, directory: Path, log: str, *, env=None, timeout=600):
    with owned_process(command, directory, log, env=env) as process:
        status = process.wait(timeout=timeout)
        if status:
            raise subprocess.CalledProcessError(status, command)
        return subprocess.CompletedProcess(command, status)


def output(command, directory: Path, *, env=None) -> str:
    return subprocess.run(command, cwd=directory, env=env, text=True, stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE, timeout=60, check=True).stdout.strip()


def measured(command):
    start = time.monotonic_ns()
    value = command()
    elapsed = time.monotonic_ns() - start
    if elapsed <= 0:
        raise ValueError("monotonic clock did not advance during application work")
    return elapsed, value


def observation(name, iterations, elapsed, unit, operations, region, work, validation, **extra):
    return {"suite": "apps", "workload": name, "iterations": iterations,
            "elapsed_ns": elapsed, "work_unit": unit, "operations": operations,
            "measurement": {"scope": "application_work", "clock": "monotonic",
                            "setup_included": False, "teardown_included": False, "region": region},
            "work": work, "validation": validation, **extra}


def require_ext4(directory: Path):
    # x86_64 Linux statfs starts with a native signed-long f_type; allocate
    # ample room for the complete native record, not a truncated syscall buffer.
    record = ctypes.create_string_buffer(256)
    libc = ctypes.CDLL(None, use_errno=True)
    if libc.statfs(os.fsencode(directory), ctypes.byref(record)) != 0:
        raise OSError(ctypes.get_errno(), "benchmark statfs")
    if ctypes.c_long.from_buffer(record).value != 0xEF53:
        raise ValueError("application data must reside on the ext4 rootdisk, not tmpfs")


def require_tools(names):
    needed = {
        "sqlite_speedtest1": ["/usr/bin/speedtest1", "/usr/bin/sqlite3"],
        "postgresql_pgbench": [str(PGBIN / name) for name in ("initdb", "postgres", "pgbench", "psql")],
        "nginx_http": ["/usr/sbin/nginx"],
        "c_multifile_build": ["/usr/bin/gcc", "/usr/bin/make"],
    }
    for name in names:
        for path in needed[name]:
            if not Path(path).is_file() or not os.access(path, os.X_OK):
                raise ValueError(f"apps-dev executable missing: {path}")


def require_identity(name: str, identifier: int):
    try:
        account = pwd.getpwnam(name)
    except KeyError:
        subprocess.run(["/bin/busybox", "addgroup", "-g", str(identifier), name], check=True)
        subprocess.run(["/bin/busybox", "adduser", "-D", "-H", "-u", str(identifier),
                        "-G", name, "-s", "/bin/sh", name], check=True)
        account = pwd.getpwnam(name)
    if (account.pw_uid, account.pw_gid) != (identifier, identifier):
        raise ValueError(f"unexpected application service identity: {name}")


def parse_speedtest_output(text: str) -> tuple[int, str]:
    complete = re.findall(r"^ *TOTAL\.+.*$", text, re.MULTILINE)
    hashes = re.findall(r"^Verification Hash: ([1-9][0-9]*) ([0-9a-f]{48})$", text, re.MULTILINE)
    if len(complete) != 1 or len(hashes) != 1:
        raise ValueError("SQLite speedtest1 did not complete with one nonempty upstream verification hash")
    size, digest = hashes[0]
    return int(size), digest


def sqlite_work(directory: Path, iterations: int, workers: int):
    del workers
    size = iterations // 32
    command = ["/usr/bin/speedtest1", "--size", str(size), "--testset", "main", "--verify",
               "--journal", "delete", "--pagesize", "4096", str(directory / "test.db")]
    elapsed, _ = measured(lambda: run_command(command, directory, "speedtest.log"))
    verification_bytes, digest = parse_speedtest_output((directory / "speedtest.log").read_text())
    if not (directory / "test.db").stat().st_size:
        raise ValueError("SQLite did not create an on-disk database")
    integrity = output(["/usr/bin/sqlite3", "-batch", "-bail", "-init", "/dev/null",
                        "test.db", "PRAGMA integrity_check;"], directory)
    if integrity != "ok":
        raise ValueError("SQLite database integrity check failed")
    return observation("sqlite_speedtest1", iterations, elapsed, "speedtest_run", 1,
                       "speedtest1_main_with_verify",
                       {"size": size, "testset": "main", "journal": "delete", "page_size": 4096},
                       {"integrity": integrity, "verification_bytes": verification_bytes,
                        "verification_digest": digest})


def parse_pgbench_output(text: str, transactions: int) -> float:
    counts = re.findall(r"^number of transactions actually processed: ([0-9]+)/([0-9]+)$", text, re.MULTILINE)
    failed = re.findall(r"^number of failed transactions: ([0-9]+)(?: .*|)$", text, re.MULTILINE)
    tps = re.findall(r"^tps = ([0-9]+(?:\.[0-9]+)?) \(without initial connection time\)$", text, re.MULTILINE)
    if counts != [(str(transactions), str(transactions))] or failed != ["0"] or len(tps) != 1:
        raise ValueError("pgbench did not commit every requested transaction without failures")
    value = float(tps[0])
    if not math.isfinite(value) or value <= 0:
        raise ValueError("pgbench did not report positive measured transaction throughput")
    return value


def postgres_work(directory: Path, iterations: int, workers: int):
    del workers
    require_identity("tkpostgres", 1001)
    Path("/dev/shm").mkdir(exist_ok=True)
    if subprocess.run(["/bin/busybox", "mountpoint", "-q", "/dev/shm"]).returncode:
        subprocess.run(["/bin/busybox", "mount", "-t", "tmpfs", "-o", "mode=1777", "tmpfs", "/dev/shm"], check=True)
    os.chown(directory, 1001, 1001)
    socket = directory / "socket"
    socket.mkdir()
    os.chown(socket, 1001, 1001)
    env = {**os.environ, "HOME": str(directory), "TMPDIR": str(directory),
           "PGHOST": str(socket), "PGPORT": "55432", "PGUSER": "tkpostgres", "PGDATABASE": "postgres"}
    def pg(name, *args):
        return ["/bin/busybox", "setuidgid", "tkpostgres", str(PGBIN / name), *map(str, args)]
    run_command(pg("initdb", "-D", directory / "data", "--locale=C", "--encoding=UTF8",
                   "--username=tkpostgres", "--auth-local=peer", "--auth-host=reject"), directory, "initdb.log", env=env)
    command = pg("postgres", "-D", directory / "data", "-k", socket, "-p", "55432",
                 "-c", "listen_addresses=", "-c", "fsync=on", "-c", "synchronous_commit=on")
    with owned_process(command, directory, "postgres.log", env=env) as server:
        try:
            deadline = time.monotonic() + 60
            while True:
                if server.poll() is not None:
                    raise ValueError("PostgreSQL exited before becoming ready")
                try:
                    ready = subprocess.run(pg("psql", "-XAtq", "-v", "ON_ERROR_STOP=1", "-c", "SELECT 1;"),
                                           cwd=directory, env=env, stdout=subprocess.PIPE,
                                           stderr=subprocess.PIPE, timeout=2, check=True)
                    if ready.stdout.strip() == b"1":
                        break
                except (subprocess.CalledProcessError, subprocess.TimeoutExpired):
                    pass
                if time.monotonic() >= deadline:
                    raise ValueError("PostgreSQL did not become ready")
                time.sleep(0.1)
            run_command(pg("pgbench", "-i", "-s", "1", "postgres"), directory, "initialize.log", env=env)
            # Only pgbench transaction execution is timed: neither initdb, server
            # startup nor the scale-1 fixture generation can dominate this sample.
            elapsed, _ = measured(lambda: run_command(
                pg("pgbench", "-n", "-c", "2", "-j", "2", "-t", iterations, "--random-seed=42", "postgres"),
                directory, "pgbench.log", env=env))
            transactions = iterations * 2
            tps = parse_pgbench_output((directory / "pgbench.log").read_text(), transactions)
            query = """SELECT (SELECT count(*) FROM pgbench_accounts),
                (SELECT count(*) FROM pgbench_history),
                (SELECT coalesce(sum(abalance),0) FROM pgbench_accounts) = (SELECT coalesce(sum(delta),0) FROM pgbench_history),
                (SELECT coalesce(sum(tbalance),0) FROM pgbench_tellers) = (SELECT coalesce(sum(delta),0) FROM pgbench_history),
                (SELECT coalesce(sum(bbalance),0) FROM pgbench_branches) = (SELECT coalesce(sum(delta),0) FROM pgbench_history);"""
            verified = output(pg("psql", "-XAtq", "-v", "ON_ERROR_STOP=1", "-c", query), directory, env=env)
            if verified != f"100000|{transactions}|t|t|t":
                raise ValueError("PostgreSQL transaction counts or committed balances disagree")
            row = observation("postgresql_pgbench", iterations, elapsed, "transaction", transactions,
                              "pgbench_transactions_with_connect",
                              {"clients": 2, "jobs": 2, "transactions_per_client": iterations, "seed": 42,
                               "scale": 1, "fsync": True, "synchronous_commit": True},
                              {"transactions": transactions, "failed": 0, "accounts": 100000, "balanced": True},
                              pgbench_tps_excluding_connect=tps)
        finally:
            # Fast shutdown via the owned foreground postmaster works before its
            # pidfile exists, too. Its own shutdown reaps PostgreSQL worker sessions.
            signal_owned_group(server, signal.SIGINT)
            try:
                status = server.wait(timeout=40)
                if status and sys.exc_info()[0] is None:
                    raise ValueError("PostgreSQL failed during fast shutdown")
            except subprocess.TimeoutExpired as error:
                raise ValueError("PostgreSQL fast shutdown timed out") from error
    return row


def http_connection(port=18080):
    return http.client.HTTPConnection("127.0.0.1", port, timeout=5)


def http_requests(connection, count: int):
    samples = []
    retained_socket = connection.sock
    for _ in range(count):
        start = time.monotonic_ns()
        connection.request("GET", "/payload.bin")
        if retained_socket is None:
            retained_socket = connection.sock
        response = connection.getresponse()
        body = response.read()
        if response.will_close or connection.sock is not retained_socket or connection.sock is None:
            raise ValueError("nginx did not retain the persistent HTTP connection")
        if response.status != 200 or body != HTTP_BODY:
            raise ValueError("nginx response status or body mismatch")
        elapsed = time.monotonic_ns() - start
        if elapsed <= 0:
            raise ValueError("nonpositive HTTP request duration")
        samples.append(elapsed)
    return samples


def nginx_work(directory: Path, iterations: int, workers: int):
    del workers
    require_identity("tknginx", 1002)
    subprocess.run(["/bin/busybox", "ifconfig", "lo", "up"], check=True)
    directory.chmod(0o755)
    (directory / "www").mkdir()
    (directory / "www/payload.bin").write_bytes(HTTP_BODY)
    config = """daemon off;
user tknginx tknginx;
worker_processes 1;
error_log stderr warn;
pid nginx.pid;
events { worker_connections 128; }
http {
    client_body_temp_path client_body_temp;
    proxy_temp_path proxy_temp;
    fastcgi_temp_path fastcgi_temp;
    uwsgi_temp_path uwsgi_temp;
    scgi_temp_path scgi_temp;
    access_log off;
    sendfile on;
    keepalive_timeout 60;
    keepalive_requests 8192;
    server { listen 127.0.0.1:18080; location / { root www; } }
}
"""
    (directory / "nginx.conf").write_text(config)
    connections = []
    with owned_process(["/usr/sbin/nginx", "-e", "stderr", "-p", str(directory) + "/",
                        "-c", str(directory / "nginx.conf")], directory, "nginx.log") as server:
        try:
            for _ in range(100):
                connection = http_connection()
                try:
                    http_requests(connection, 1)
                    connections.append(connection)
                    break
                except OSError:
                    connection.close()
                    if server.poll() is not None:
                        raise ValueError("nginx exited before becoming ready")
                    time.sleep(0.1)
                except BaseException:
                    connection.close()
                    raise
            if not connections:
                raise ValueError("nginx did not become ready")
            second = http_connection()
            connections.append(second)
            http_requests(second, 1)
            # Start both client threads outside timing, as well as warming
            # connections. The barrier prevents one thread warming both slots.
            with ThreadPoolExecutor(max_workers=2) as pool:
                ready = threading.Barrier(3)
                warm = [pool.submit(ready.wait) for _ in connections]
                ready.wait()
                for future in warm:
                    future.result()
                def requests():
                    futures = [pool.submit(http_requests, connection, iterations // 2 + (index < iterations % 2))
                               for index, connection in enumerate(connections)]
                    return [sample for future in futures for sample in future.result()]
                elapsed, samples = measured(requests)
            if len(samples) != iterations or server.poll() is not None:
                raise ValueError("HTTP workload did not finish on its live nginx server")
            samples.sort()
            quantiles = {f"request_p{percent}_ns": samples[math.ceil(iterations * percent / 100) - 1]
                         for percent in (50, 95, 99)}
            row = observation("nginx_http", iterations, elapsed, "request", iterations,
                              "persistent_http_requests_with_validation",
                              {"clients": 2, "body_bytes": 4096, "keepalive": True},
                              {"responses": iterations, "status": 200, "body_matches": iterations,
                               "bytes": iterations * len(HTTP_BODY)}, request_samples=len(samples), **quantiles)
        finally:
            for connection in connections:
                connection.close()
            if server.poll() is None:
                signal_owned_group(server, signal.SIGQUIT)
                try:
                    status = server.wait(timeout=20)
                except subprocess.TimeoutExpired:
                    signal_owned_group(server, signal.SIGKILL)
                    server.wait()
                    raise ValueError("nginx graceful shutdown timed out")
                if status != 0:
                    raise ValueError("nginx failed during graceful shutdown")
    return row


def prepare_c_build(directory: Path, iterations: int):
    units = 32 + iterations // 32
    functions = units * 64
    declarations = ["#include <stdint.h>"]
    for unit in range(units):
        declarations.append(f"uint64_t unit{unit}(uint64_t x);")
        source = ["#include <stdint.h>"]
        for function in range(64):
            key = unit * 64 + function + 1
            source.append(f"uint64_t f{key}(uint64_t x) {{ return x * UINT64_C({key}) + UINT64_C({key * key}); }}")
        calls = " + ".join(f"f{unit * 64 + function + 1}(x)" for function in range(64))
        source.append(f"uint64_t unit{unit}(uint64_t x) {{ return {calls}; }}")
        (directory / f"unit{unit}.c").write_text("\n".join(source) + "\n")
    (directory / "units.h").write_text("\n".join(declarations) + "\n")
    calls = " + ".join(f"unit{unit}(seed)" for unit in range(units))
    (directory / "main.c").write_text(
        '#include "units.h"\n#include <stdio.h>\n#include <stdlib.h>\n#include <inttypes.h>\n'
        'int main(int argc, char **argv) { if (argc != 2) return 2;\n'
        'uint64_t seed = strtoull(argv[1], NULL, 10);\n'
        f'printf("%" PRIu64 "\\n", {calls}); return 0; }}\n')
    objects = " ".join([f"unit{unit}.o" for unit in range(units)] + ["main.o"])
    (directory / "Makefile").write_text(
        "CC = /usr/bin/gcc\nCFLAGS = -O2 -Wall -Wextra -Werror\n"
        f"OBJECTS = {objects}\nprobe: $(OBJECTS)\n\t$(CC) -o $@ $(OBJECTS)\n"
        "%.o: %.c units.h\n\t$(CC) $(CFLAGS) -c -o $@ $<\n")
    checksum = functions * (functions + 1) * (2 * functions + 1) // 6 + 7 * functions * (functions + 1) // 2
    return units + 1, checksum


def verify_c_build(directory: Path, units: int, checksum: int):
    if len(list(directory.glob("*.o"))) != units or not os.access(directory / "probe", os.X_OK):
        raise ValueError("multi-file build did not produce every object and executable")
    if output([str(directory / "probe"), "7"], directory) != str(checksum):
        raise ValueError("compiled program did not compute the expected full result")
    return {"object_files": units, "program_result": checksum, "executable": True}


def c_build_work(directory: Path, iterations: int, workers: int):
    units, checksum = prepare_c_build(directory, iterations)
    elapsed, _ = measured(lambda: run_command(["/usr/bin/make", f"-j{workers}", "probe"], directory, "make.log"))
    validation = verify_c_build(directory, units, checksum)
    return observation("c_multifile_build", iterations, elapsed, "translation_unit", units,
                       "make_compile_and_link",
                       {"translation_units": units, "functions_per_unit": 64, "jobs": workers,
                        "optimization": "-O2", "seed": 7}, validation)


def main(argv):
    if len(argv) != 3 or argv[1] not in SELECTIONS or not argv[2].isdigit():
        raise ValueError("usage: benchmark.py apps|app-sqlite|app-postgresql|app-nginx|app-c-build ITERATIONS")
    iterations = int(argv[2])
    workers = int(os.environ.get("KERNEL_BENCH_WORKERS", "4"))
    if not 32 <= iterations <= 4096 or workers not in (1, 4):
        raise ValueError("applications need 32..4096 iterations and 1 or 4 build workers")
    if os.geteuid() != 0:
        raise ValueError("formal application benchmark runs only in the prepared root guest")
    names = SELECTIONS[argv[1]]
    require_tools(names)
    base = Path("/var/lib/thekernel-bench")
    base.mkdir(parents=True, exist_ok=True)
    require_ext4(base)
    os.environ.update({"LC_ALL": "C", "LANG": "C", "TZ": "UTC"})
    workloads = {"sqlite_speedtest1": sqlite_work, "postgresql_pgbench": postgres_work,
                 "nginx_http": nginx_work, "c_multifile_build": c_build_work}
    for name in names:
        directory = Path(tempfile.mkdtemp(prefix=name + "-", dir=base))
        os.environ.update({"HOME": str(directory), "TMPDIR": str(directory)})
        print(f"THEKERNEL_BENCH_APP_BEGIN {name}", flush=True)
        try:
            row = workloads[name](directory, iterations, workers)
        except Exception:
            for log in sorted(directory.glob("*.log")):
                print(f"application log {log.name}:\n" + log.read_text(errors="replace")[-16000:], file=sys.stderr)
            # The runner discards this private guest disk. Do not unlink a
            # service's data directory if shutdown itself was the failure.
            raise
        shutil.rmtree(directory)
        print(json.dumps(row, separators=(",", ":")), flush=True)


if __name__ == "__main__":
    try:
        main(sys.argv)
    except Exception as error:
        print(f"THEKERNEL_BENCH_APP_FAIL {type(error).__name__}: {error}", file=sys.stderr, flush=True)
        sys.exit(1)
