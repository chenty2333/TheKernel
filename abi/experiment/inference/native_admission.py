"""Evaluator-only, fixed neutral admission control; never starts a trial.

The native host-side process alone binds the existing Codex auth store read-only.
No participant prompt, shell command, raw RPC, headers or URLs enter this program.
"""
import argparse
import asyncio
from contextlib import asynccontextmanager, suppress
import json
import os
from pathlib import Path
import pwd
import re
import secrets
import stat
import subprocess
import sys
import tempfile

MODEL, EFFORT, TIER = "gpt-6.2-astra", "xhigh", "default"
DESTINATION = b"chatgpt.com:443"
PROXY_SOCKET = "/egress.sock"
NATIVE = "/codex"
CODEX_VERSION = "codex-cli 0.170.0"
HEADER_LIMIT = 4096
PROTOCOL_LIMIT = 2 * 1024 * 1024
OFF = ("apps", "plugins", "remote_plugin", "goals", "hooks", "memories",
       "shell_tool", "shell_snapshot", "shell_snapshot_v2", "multi_agent_v2",
       "view_image", "image_generation", "skill_mcp_dependency_install", "code_mode",
       "sleep_tool", "current_time_reminder", "send_message_to_user_async",
       "request_permissions_tool", "token_budget", "tool_suggest", "deferred_executor")
NEUTRAL_WORKER_ARGS = {"action": "shell", "body": "ABI_INFERENCE_NEUTRAL_NO_COMMAND"}
NATIVE_ERRORS = {
    "badRequest", "internalServerError", "modelNotFound", "policyCapacityUnavailable",
    "rateLimitExceeded", "sandboxError", "serverOverloaded", "unauthorized", "usageLimitExceeded",
    "httpConnectionFailed", "responseStreamConnectionFailed", "responseStreamDisconnected",
    "responseTooManyFailedAttempts",
}
PUBLIC_HTTP_CODES = {400, 401, 403, 404, 408, 409, 422, 429, 500, 502, 503, 504}
INERT_ITEMS = {"userMessage", "agentMessage", "reasoning", "contextCompaction", "dynamicToolCall"}


class AdmissionError(ValueError):
    """Only fixed nonsecret diagnostics authored below."""


def valid_connect(request):
    if len(request) > HEADER_LIMIT or not request.endswith(b"\r\n\r\n"):
        return False
    start, *headers = request[:-4].split(b"\r\n")
    if start != b"CONNECT " + DESTINATION + b" HTTP/1.1":
        return False
    seen = set()
    for header in headers:
        key, sep, val = header.partition(b":")
        key, val = key.lower(), val.strip()
        if not sep or key in seen or key not in {b"host", b"user-agent", b"proxy-connection"}:
            return False
        if re.fullmatch(rb"[ -~]{1,512}", val) is None or (key == b"host" and val != DESTINATION):
            return False
        # Codex's pinned WebSocket transport includes this hop-by-hop header.
        # No CONNECT header, including this one, is sent upstream.
        if key == b"proxy-connection" and val.lower() != b"keep-alive":
            return False
        seen.add(key)
    return True


def denied_kind(head):
    first = head.split(b"\r\n", 1)[0].split(b" ")
    if len(first) != 3 or first[0] != b"CONNECT":
        return "malformed"
    return {
        DESTINATION: "approved_authority_bad_connect_headers",
        b"auth.openai.com:443": "openai_auth",
        b"api.openai.com:443": "openai_api",
        b"ab.chatgpt.com:443": "openai_telemetry",
        b"statsigapi.net:443": "telemetry_other",
        b"events.statsigapi.net:443": "telemetry_other",
    }.get(first[1], "other_authority")


def native_error(error):
    if not isinstance(error, dict):
        error = {}
    info = error.get("codexErrorInfo")
    kind, details = (next(iter(info.items())) if isinstance(info, dict) and len(info) == 1
                     else (info, None))
    http_status = details.get("httpStatusCode") if isinstance(details, dict) else None
    # Strings are inspected but never forwarded. Only fixed diagnostic classes may leave.
    text = error.get("message")
    text = text.lower() if isinstance(text, str) else ""
    if any(term in text for term in ("tls", "certificate", "rustls")):
        transport = "tls"
    elif any(term in text for term in ("connect", "transport", "disconnect", "stream")):
        transport = "transport"
    else:
        transport = None
    return {"kind": kind if isinstance(kind, str) and kind in NATIVE_ERRORS else "other",
            "http_status": http_status if type(http_status) is int and http_status in PUBLIC_HTTP_CODES else None,
            "transport_class": transport}


def account_kind(reply):
    account = reply.get("account")
    if not isinstance(account, dict) or account.get("type") != "chatgpt":
        raise AdmissionError("native managed ChatGPT account unavailable")
    return "chatgpt"


def restricted_catalog(doc):
    selected = [m for m in doc["models"] if m["slug"] == MODEL]
    if len(selected) != 1 or selected[0].get("tool_mode") != "code_mode_only" or (
        not selected[0].get("use_responses_lite") or "apply_patch_tool_type" not in selected[0]
    ):
        raise AdmissionError("unexpected exact-model source catalog")
    row = selected[0] | {"tool_mode": "direct", "shell_type": "disabled",
                         "apply_patch_tool_type": None, "experimental_supported_tools": []}
    return doc | {"models": [row]}


async def pump(reader, writer):
    while block := await reader.read(16384):
        writer.write(block)
        await writer.drain()
    if writer.can_write_eof():
        writer.write_eof()


async def splice(a, b):
    ar, aw = a
    br, bw = b
    try:
        await asyncio.gather(pump(ar, bw), pump(br, aw))
    finally:
        aw.close()
        bw.close()


class Egress:
    """Discard local CONNECT headers; then relay only opaque provider TLS."""
    def __init__(self):
        self.allowed = self.denied = self.upstream_errors = 0
        self.tasks = set()
        self.denials = {}

    async def connection(self, reader, writer):
        task = asyncio.current_task()
        self.tasks.add(task)
        upstream = None
        try:
            head = await asyncio.wait_for(reader.readuntil(b"\r\n\r\n"), 3)
            if not valid_connect(head):
                self.denied += 1
                category = denied_kind(head)
                self.denials[category] = self.denials.get(category, 0) + 1
                writer.write(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
                await writer.drain()
                return
            self.allowed += 1
            try:
                upstream = await asyncio.wait_for(asyncio.open_connection("chatgpt.com", 443), 15)
            except (OSError, TimeoutError):
                self.upstream_errors += 1
                writer.write(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")
                await writer.drain()
                return
            writer.write(b"HTTP/1.1 200 Connection established\r\n\r\n")
            await writer.drain()
            await splice((reader, writer), upstream)
        except (TimeoutError, OSError, asyncio.LimitOverrunError, asyncio.IncompleteReadError):
            if upstream is None:
                self.denied += 1
                self.denials["invalid_framing"] = self.denials.get("invalid_framing", 0) + 1
        finally:
            self.tasks.discard(task)
            writer.close()
            if upstream is not None:
                upstream[1].close()

    def stats(self):
        return {"upstream_attempts": self.allowed, "denied": self.denied,
                "upstream_errors": self.upstream_errors, "denial_classes": self.denials}


async def namespace_bridge(reader, writer):
    try:
        target = await asyncio.open_unix_connection(PROXY_SOCKET)
        await splice((reader, writer), target)
    except (OSError, TimeoutError):
        writer.close()


async def start_native():
    async with await asyncio.start_server(namespace_bridge, "127.0.0.1", 0) as server:
        port = server.sockets[0].getsockname()[1]
        env = os.environ | {"HTTPS_PROXY": f"http://127.0.0.1:{port}",
                            "HTTP_PROXY": f"http://127.0.0.1:{port}", "NO_PROXY": ""}
        command = [
            NATIVE, "app-server", "--listen", "stdio://", "--strict-config",
            "-c", 'model_catalog_json="/catalog.json"',
            "-c", 'web_search="disabled"', "-c", f'model_reasoning_effort="{EFFORT}"',
            "-c", "agents.enabled=false", "-c", 'forced_login_method="chatgpt"',
            "--enable", "skip_host_skill_discovery",
            "-c", "tools.experimental_request_user_input.enabled=false",
            "-c", "tools.update_plan.enabled=false", "-c", "analytics.enabled=false",
            "-c", "features.code_mode_host.disable_in_process_fallback=true",
        ]
        for feature in OFF:
            command.extend(("--disable", feature))
        process = await asyncio.create_subprocess_exec(*command, env=env)
        return await process.wait()


async def transport_check():
    # This check mounts no auth file and does not ask the host to connect out.
    assert not Path("/home").exists() and not Path("/state/auth.json").exists()
    try:
        _, writer = await asyncio.wait_for(asyncio.open_connection("1.1.1.1", 443), 0.5)
    except (OSError, TimeoutError):
        pass
    else:
        writer.close()
        raise AdmissionError("network namespace allowed direct egress")
    async with await asyncio.start_server(namespace_bridge, "127.0.0.1", 0) as server:
        reader, writer = await asyncio.open_connection("127.0.0.1", server.sockets[0].getsockname()[1])
        writer.write(b"CONNECT auth.openai.com:443 HTTP/1.1\r\n\r\n")
        await writer.drain()
        reply = await asyncio.wait_for(reader.readuntil(b"\r\n\r\n"), 4)
        writer.close()
        if not reply.startswith(b"HTTP/1.1 403 "):
            raise AdmissionError("unapproved destination was not rejected")
    return 0


class Control:
    def __init__(self, process, worker_spec, nonce):
        self.process, self.spec, self.nonce = process, worker_spec, nonce
        self.rpc_id = 0
        self.thread = self.turn = self.message = self.status = self.usage = None
        self.calls = 0

    async def send(self, row):
        self.process.stdin.write(json.dumps(row).encode() + b"\n")
        await self.process.stdin.drain()

    async def read(self):
        line = await self.process.stdout.readline()
        if not line:
            raise AdmissionError("native stdio closed")
        row = json.loads(line)
        if not isinstance(row, dict):
            raise AdmissionError("invalid native control frame")
        return row

    async def request(self, method, params):
        self.rpc_id += 1
        ident = self.rpc_id
        await self.send({"id": ident, "method": method, "params": params})
        while True:
            row = await self.read()
            if row.get("id") == ident and "method" not in row:
                if "result" not in row:
                    raise AdmissionError(f"native rejected fixed {method}")
                return row["result"]
            await self.event(row)

    async def event(self, row):
        method = row.get("method")
        p = row.get("params", {})
        if "id" in row and method is not None:
            if not (method == "item/tool/call" and self.spec and self.calls == 0 and self.turn
                    and p.get("threadId") == self.thread and p.get("turnId") == self.turn
                    and p.get("tool") == self.spec["name"] and p.get("namespace") is None
                    and p.get("arguments") == NEUTRAL_WORKER_ARGS):
                raise AdmissionError("unexpected native server request; no response dispatched")
            self.calls += 1
            await self.send({"id": row["id"], "result": {"success": True, "contentItems": [
                {"type": "inputText", "text": self.nonce}]}})
            return
        if not self.thread or p.get("threadId") != self.thread:
            return
        if method == "model/rerouted":
            print(json.dumps({"native_event": "model/rerouted"}), flush=True)
            raise AdmissionError("native rerouted")
        if method == "error":
            will_retry = p.get("willRetry") is True
            print(json.dumps({"native_event": "error", "will_retry": will_retry,
                              **native_error(p.get("error"))}), flush=True)
            if not will_retry:
                raise AdmissionError("native terminal inference error")
            return
        if method == "turn/started":
            turn = p["turn"]["id"]
            if self.turn not in (None, turn):
                raise AdmissionError("unexpected extra turn")
            self.turn = turn
        elif method == "turn/completed":
            if self.turn != p["turn"]["id"]:
                raise AdmissionError("unexpected completed turn")
            self.status = p["turn"]["status"]
            if self.status == "failed":
                print(json.dumps({"native_event": "turn_failed", **native_error(p["turn"].get("error"))}),
                      flush=True)
        elif p.get("turnId") == self.turn and method in ("item/started", "item/completed"):
            item = p["item"]
            if item["type"] not in INERT_ITEMS:
                raise AdmissionError("unexpected native item type")
            if method == "item/completed" and item["type"] == "agentMessage" and item.get("phase") == "final_answer":
                self.message = item["text"]
        elif method == "thread/tokenUsage/updated" and p.get("turnId") == self.turn:
            total = p["tokenUsage"]["total"]
            self.usage = {key: value for key, value in total.items()
                          if key in ("inputTokens", "cachedInputTokens", "outputTokens", "reasoningOutputTokens",
                                     "totalTokens") and type(value) is int}

    async def no_mcp(self, **params):
        reply = await self.request("mcpServerStatus/list", {"limit": 1, **params})
        if reply["data"] or reply.get("nextCursor"):
            raise AdmissionError("native control must not have MCP servers")

    async def run(self):
        await self.request("initialize", {"clientInfo": {"name": "thekernel-neutral-admission", "version": "0.1"},
                                          "capabilities": {"experimentalApi": True}})
        await self.send({"method": "initialized"})
        assert account_kind(await self.request("account/read", {"refreshToken": False})) == "chatgpt"
        print("account_type=chatgpt", flush=True)
        await self.no_mcp()
        result = await self.request("thread/start", {
            "ephemeral": True, "cwd": "/neutral", "environments": [],
            "dynamicTools": [self.spec] if self.spec else [], "approvalPolicy": "never",
            "sandbox": "read-only", "allowProviderModelFallback": False,
            "model": MODEL, "serviceTier": TIER,
        })
        thread = result["thread"]
        if (result["model"] != MODEL or result.get("reasoningEffort") != EFFORT
                or result.get("serviceTier") != TIER or result["instructionSources"]
                or thread["ephemeral"] is not True or thread["environments"] != [] or thread["turns"] != []
                or thread["path"] is not None or thread["parentThreadId"] is not None
                or thread["forkedFromId"] is not None or thread["attachedToThreadId"] is not None
                or thread["sessionId"] != thread["id"]):
            raise AdmissionError("unexpected effective model, effort, tier, tools or thread history")
        self.thread = thread["id"]
        await self.no_mcp(threadId=self.thread)
        print(json.dumps({"model": MODEL, "effort": EFFORT, "tier": TIER,
                          "ephemeral": True, "neutral_worker_advertised": bool(self.spec)}), flush=True)
        if self.spec:
            prompt = ("Neutral controller transport check. Call trial_worker exactly once with " +
                      json.dumps(NEUTRAL_WORKER_ARGS) +
                      ". Do not execute a command. After it returns, reply with its returned text exactly and nothing else.")
        else:
            prompt = f"Reply exactly with this random nonce and nothing else: {self.nonce}"
        started = await self.request("turn/start", {"threadId": self.thread, "environments": [],
                                                 "effort": EFFORT, "input": [{"type": "text", "text": prompt}]})
        turn = started["turn"]["id"]
        if self.turn not in (None, turn):
            raise AdmissionError("turn identifier changed")
        self.turn = turn
        while self.status is None:
            await self.event(await self.read())
        if self.status != "completed" or self.message != self.nonce or self.calls != int(bool(self.spec)):
            raise AdmissionError("neutral inference completion, nonce, or worker count did not match")
        print(json.dumps({"status": "completed", "nonce_matched": True, "mock_worker_calls": self.calls,
                          "command_dispatches": 0, "usage": self.usage}), flush=True)


def sandbox_command(native, state, egress, catalog, store, mode):
    return [
        "/usr/bin/bwrap", "--unshare-all", "--unshare-user", "--new-session", "--die-with-parent", "--disable-userns",
        "--cap-drop", "ALL", "--clearenv", "--proc", "/proc", "--dev", "/dev", "--dir", "/neutral",
        "--dir", "/tmp", "--ro-bind", "/usr/lib64", "/usr/lib64", "--symlink", "usr/lib64", "/lib64",
        "--ro-bind", "/usr/bin/python3.14", "/usr/bin/python3.14", "--ro-bind", str(native), NATIVE,
        "--ro-bind", str(Path(__file__).resolve()), "/admission.py", "--bind", str(state), "/state",
        "--ro-bind", str(egress), PROXY_SOCKET, "--ro-bind", str(catalog), "/catalog.json",
        "--ro-bind", "/etc/pki/ca-trust/extracted/pem/tls-ca-bundle.pem", "/ca.pem",
        "--setenv", "SSL_CERT_FILE", "/ca.pem", "--setenv", "HOME", "/neutral",
        "--setenv", "CODEX_HOME", "/state", "--setenv", "LANG", "C.UTF-8",
        "--setenv", "PATH", "/no-host-bin", "--chdir", "/neutral",
        # Preserve system-level precedence if this host has installed policy.
        "--ro-bind-try", "/etc/codex", "/etc/codex",
        *([] if store is None else ["--ro-bind", str(store), "/state/auth.json"]),
        "/usr/bin/python3.14", "-I", "-B", "/admission.py", mode,
    ]


def verify_native(codex):
    if not os.environ.get("ROUND4_GUARD_PID"):
        raise AdmissionError("execute the inference scope under host_timing_guard.py")
    if not codex.is_absolute() or codex.resolve(strict=True) != codex:
        raise AdmissionError("expected a physical native executable")
    if not trusted_file(codex, writable_owner=True):
        raise AdmissionError("native executable ownership or mode is not trusted")
    with codex.open("rb") as binary:
        if binary.read(4) != b"\x7fELF":
            raise AdmissionError("the Codex user launcher is not admissible")
    version = subprocess.check_output([str(codex), "--version"], env={"PATH": "/usr/bin:/bin"},
                                      stderr=subprocess.DEVNULL, timeout=5).decode().strip()
    if version != CODEX_VERSION:
        raise AdmissionError("expected the pinned native Codex release")


def trusted_file(path, *, writable_owner=False):
    if not path.is_absolute() or path.resolve(strict=True) != path:
        return False
    meta = path.lstat()
    forbidden = 0o022 if writable_owner else 0o222
    return stat.S_ISREG(meta.st_mode) and meta.st_uid in (0, os.getuid()) and not meta.st_mode & forbidden


def existing_account_store():
    store = Path(pwd.getpwuid(os.getuid()).pw_dir) / ".codex/auth.json"
    attrs = store.lstat()  # Never open or read the token file ourselves.
    if store.resolve(strict=True) != store or not stat.S_ISREG(attrs.st_mode) or (
        attrs.st_uid != os.getuid() or stat.S_IMODE(attrs.st_mode) != 0o600
    ):
        raise AdmissionError("existing managed auth file is not a private physical file")
    return store


async def _close_scope(process, egress, diagnostics):
    try:
        if diagnostics is not None:
            print(json.dumps(egress.stats(), sort_keys=True), file=diagnostics, flush=True)
    finally:
        try:
            if process.returncode is None:
                with suppress(ProcessLookupError):
                    process.terminate()
                try:
                    await asyncio.wait_for(process.wait(), 5)
                except TimeoutError:
                    with suppress(ProcessLookupError):
                        process.kill()
                    await asyncio.wait_for(process.wait(), 5)
        finally:
            tasks = tuple(egress.tasks)
            for task in tasks:
                task.cancel()
            await asyncio.gather(*tasks, return_exceptions=True)


@asynccontextmanager
async def _sandboxed_process(codex, public_catalog, private_state, store, diagnostics):
    verify_native(codex)
    if not private_state.is_absolute() or private_state.resolve() != private_state:
        raise AdmissionError("expected a normalized absolute private state directory")
    private_state.mkdir(mode=0o700, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=private_state, prefix="ia-") as workname:
        work = Path(workname)
        state, catalog, path = work / "state", work / "catalog.json", work / "egress.sock"
        state.mkdir(mode=0o700)
        if store is not None:
            (state / "auth.json").touch(mode=0o600)
        if not trusted_file(public_catalog):
            raise AdmissionError("expected the protected pinned release catalog")
        catalog.write_text(json.dumps(restricted_catalog(json.loads(public_catalog.read_bytes()))))
        egress = Egress()
        mode = "_transport" if store is None else "_bridge"
        async with await asyncio.start_unix_server(egress.connection, path, limit=HEADER_LIMIT):
            process = await asyncio.create_subprocess_exec(
                *sandbox_command(codex, state, path, catalog, store, mode),
                stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE,
                stderr=None if store is None else asyncio.subprocess.DEVNULL,
                limit=PROTOCOL_LIMIT, start_new_session=True,
            )
            try:
                yield process, egress
            finally:
                await _close_scope(process, egress, diagnostics)


@asynccontextmanager
async def isolated_app_server(codex, public_catalog, private_state, *, diagnostics=None):
    """Fixed native route for the trusted controller only.

    The controller owns the private stdio connection and sends the explicit
    empty environment lists and canonical cwd "/neutral". It must never
    relay raw RPC or handles to subjects. No account/status RPC goes to subjects.
    """
    async with _sandboxed_process(codex, public_catalog, private_state, existing_account_store(),
                                  diagnostics) as (process, egress):
        yield process
        if not egress.allowed or egress.denied or egress.upstream_errors:
            raise AdmissionError("unexpected egress contract counters")


async def supervisor(args, spec):
    async with asyncio.timeout(180):
        if args.mode == "transport":
            async with _sandboxed_process(args.codex, args.catalog, args.private_state,
                                          None, sys.stdout) as (process, egress):
                if await process.wait() != 0 or egress.stats() != {
                    "upstream_attempts": 0, "denied": 1, "upstream_errors": 0,
                    "denial_classes": {"openai_auth": 1},
                }:
                    raise AdmissionError("namespace or forbidden egress check failed")
                print("direct_egress_blocked=true forbidden_connect_blocked=true auth_not_mounted=true", flush=True)
        else:
            async with isolated_app_server(args.codex, args.catalog, args.private_state,
                                           diagnostics=sys.stdout) as process:
                await Control(process, spec, secrets.token_hex(16)).run()


def main():
    if sys.argv[1:] == ["_transport"]:
        return asyncio.run(transport_check())
    if sys.argv[1:] == ["_bridge"]:
        return asyncio.run(start_native())

    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("mode", choices=("transport", "neutral", "neutral-worker"))
    p.add_argument("--codex", type=Path, required=True, help="trusted native Codex binary, not the user launcher")
    p.add_argument("--catalog", type=Path, required=True, help="trusted public catalog from native release tag")
    p.add_argument("--private-state", type=Path, required=True)
    args = p.parse_args()
    # The source file is mounted only into the clean native supervisor.
    # No user-supplied commands or config are forwarded to Codex.
    if not os.environ.get("ROUND4_GUARD_PID"):
        p.error("execute this evaluator control under host_timing_guard.py")
    try:
        spec = None
        if args.mode == "neutral-worker":
            sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
            from study_settings import TOOL_SPEC
            spec = TOOL_SPEC
        asyncio.run(supervisor(args, spec))
    except AdmissionError as error:
        print(f"neutral control blocked: {error}", file=sys.stderr, flush=True)
        return 1
    except (OSError, ValueError, KeyError, TypeError, AssertionError, subprocess.SubprocessError) as error:
        # Error objects from native RPC can contain host/account details. Do not print them.
        print(f"neutral control blocked ({type(error).__name__})", file=sys.stderr, flush=True)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
