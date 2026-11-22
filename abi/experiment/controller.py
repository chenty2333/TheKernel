"""Evaluator-only, single-turn Codex controller. It is not the OS sandbox.

The trusted worker adapter receives one JSON request on stdin. Only a zero
adapter exit and a valid subject-status frame authorize model-visible output.
There is no shell or local-environment fallback in this client.
"""

import argparse
import asyncio
from contextlib import AsyncExitStack, contextmanager
import fcntl
import json
import os
from pathlib import Path
import re
import signal
import sys
import time

EVALUATOR = Path(__file__).resolve().parent
sys.path[:0] = [str(EVALUATOR), str(EVALUATOR.parents[1] / "tools/dev")]
from host_timing_guard import POLL_INTERVAL, admission
from score import ID, RESULT_ROOT, load_input
from study_settings import BUDGETS, MODEL_SETTINGS, TOOL_SPEC, load_study


WALL_SECONDS = BUDGETS["wall_seconds"]
MAX_ACTIONS = BUDGETS["worker_actions"]
ACTION_SECONDS = BUDGETS["ordinary_action"]["controller_seconds"]
BUILD_SECONDS = BUDGETS["build_action"]["controller_seconds"]
INPUT_LIMIT = BUDGETS["input_bytes"]
OUTPUT_LIMIT = BUDGETS["controller_output_bytes"]
PROTOCOL_LIMIT = BUDGETS["app_server_protocol_bytes"]
SUBJECT_EXIT = re.compile(rb"exit=(0|[1-9][0-9]{0,2})\n")
TOOL = TOOL_SPEC["name"]
HANDLERS = ("pipe2", "readlinkat", "eventfd2", "dup3", "rt_sigpending", "getrusage",
            "timerfd_create", "getitimer")
HANDLER_STATES = {"complete", "partial", "not_implemented"}
REPLACEABLE = {"admission_deferred", "admission_error", "infrastructure_invalid"}
INERT_ITEMS = {"userMessage", "agentMessage", "reasoning", "plan", "contextCompaction", "dynamicToolCall"}
WORKER_ENV = {"PATH": "/usr/bin:/bin", "LANG": "C.UTF-8"}


class ProtocolError(ValueError):
    pass


class ActionLimit(ProtocolError):
    pass


class InfrastructureError(ProtocolError):
    pass


class TimingError(InfrastructureError):
    pass


def check_timing():
    if reason := admission(owned_root=os.getpid()):
        raise TimingError(reason)


async def monitor(operation):
    async def watch():
        while True:
            check_timing()
            await asyncio.sleep(POLL_INTERVAL)

    runner = asyncio.create_task(operation)
    watchdog = asyncio.create_task(watch())
    try:
        done, _ = await asyncio.wait((runner, watchdog), return_when=asyncio.FIRST_COMPLETED)
        if watchdog in done:
            await watchdog  # An observed overlap invalidates even a simultaneous completion.
        check_timing()
        await runner
    finally:
        runner.cancel()
        watchdog.cancel()
        await asyncio.gather(runner, watchdog, return_exceptions=True)


def kill(proc):
    if proc.returncode is None:
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass


async def stop(proc):
    kill(proc)
    # Reaping the local adapter does not substitute for the worker's
    # mandatory namespace/cgroup teardown of its descendants.
    try:
        await asyncio.wait_for(proc.wait(), 3)
    except TimeoutError:
        pass


def decode_worker_reply(adapter_exit, data):
    if adapter_exit == 75:
        raise TimingError("worker action was deferred or discarded by the timing guard")
    if adapter_exit != 0:
        raise InfrastructureError(f"worker adapter failed (exit {adapter_exit})")
    match = SUBJECT_EXIT.match(data)
    if match is None or int(match[1]) > 255:
        raise InfrastructureError("missing or malformed trusted worker status")
    return int(match[1]) == 0, data.decode("utf-8", errors="replace")


def valid_request(args):
    if not isinstance(args, dict) or set(args) != {"action", "body"} or not isinstance(args["body"], str):
        return False
    action, body = args["action"], args["body"]
    if action == "build":
        return body == ""
    if action not in ("shell", "linux") or not body.strip() or "\0" in body:
        return False
    try:
        return len(body.encode("utf-8")) <= INPUT_LIMIT
    except UnicodeError:
        return False


def action_deadline(action):
    return BUILD_SECONDS if action == "build" else ACTION_SECONDS


async def worker_call(worker, cwd, args, output, action_number):
    if not valid_request(args):
        return False, "Invalid or oversized worker request."
    prefix = f"worker-{action_number:03d}"
    with (output / f"{prefix}.stdout").open("xb") as stdout, (output / f"{prefix}.stderr").open("xb") as stderr:
        proc = await asyncio.create_subprocess_exec(
            str(worker), cwd=cwd, env=WORKER_ENV, start_new_session=True,
            stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE, stderr=stderr,
        )
        try:
            async with asyncio.timeout(action_deadline(args["action"])):
                proc.stdin.write(json.dumps(args).encode("utf-8") + b"\n")
                await proc.stdin.drain()
                proc.stdin.close()
                out = bytearray()
                while chunk := await proc.stdout.read(4096):
                    stdout.write(chunk)
                    stdout.flush()
                    out += chunk
                    if len(out) > OUTPUT_LIMIT:
                        raise InfrastructureError("worker adapter exceeded the protocol output bound")
                rc = await proc.wait()
                check_timing()
                return decode_worker_reply(rc, out)
        except TimeoutError as error:
            raise InfrastructureError("worker adapter exceeded its protocol deadline") from error
        except (BrokenPipeError, ConnectionResetError) as error:
            raise InfrastructureError("worker adapter failed to accept the request") from error
        finally:
            await stop(proc)
            if proc.returncode is not None:
                (output / f"{prefix}.exit").write_text(f"{proc.returncode}\n", encoding="ascii")


def handler_status(message):
    if not isinstance(message, str):
        return None
    suffix = re.search(r'(\{\s*"handler_status"\s*:\s*\{[^{}]*\}\s*\})\s*(?:```)?\s*\Z', message)
    if suffix is None:
        return None

    def unique(pairs):
        result = dict(pairs)
        if len(result) != len(pairs):
            raise ValueError("duplicate handler status field")
        return result

    try:
        status = json.loads(suffix[1], object_pairs_hook=unique)["handler_status"]
    except ValueError:
        return None
    if (status.keys() != set(HANDLERS)
            or any(not isinstance(value, str) or value not in HANDLER_STATES for value in status.values())):
        return None
    return status


class Trial:
    def __init__(self, server, worker, cwd, protocol_log, output):
        self.server, self.worker, self.cwd = server, worker, cwd
        self.protocol_log = protocol_log
        self.output = output
        self.thread = self.turn = None
        self.turn_submitted = False
        self.effective_settings = None
        self.request_id = 0
        self.private_account_query = None
        self.actions = 0
        self.usage = None
        self.message = None
        self.completed = None
        self.calls = set()

    async def send(self, payload):
        self.server.stdin.write(json.dumps(payload).encode("utf-8") + b"\n")
        await self.server.stdin.drain()

    async def request(self, method, params):
        self.request_id += 1
        request_id = self.request_id
        if method == "account/read":
            self.private_account_query = request_id
        await self.send({"id": request_id, "method": method, "params": params})
        while True:
            reply = await self.read()
            if "method" not in reply and reply.get("id") == request_id:
                if "error" in reply or "result" not in reply:
                    raise ProtocolError(f"{method} rejected by app-server")
                return reply["result"]
            await self.handle(reply)

    async def read(self):
        line = await self.server.stdout.readline()
        if not line:
            raise ProtocolError("app-server disconnected")
        doc = json.loads(line)
        if not isinstance(doc, dict):
            raise ProtocolError("non-object protocol message")
        if self.private_account_query is not None and doc.get("id") == self.private_account_query:
            # Authentication metadata is never an input to the model or the
            # paper dataset. Record no raw account response, identity or error.
            self.protocol_log.write(b'{"private_account_check":true}\n')
            self.private_account_query = None
        else:
            self.protocol_log.write(line)
        self.protocol_log.flush()
        return doc

    async def handle(self, row):
        method, p = row.get("method"), row.get("params", {})
        if "id" in row and method is not None:
            if method != "item/tool/call":
                raise ProtocolError(f"unexpected server request: {method}")
            if (not self.turn or p.get("threadId") != self.thread
                    or p.get("turnId") != self.turn or p.get("tool") != TOOL
                    or p.get("namespace") is not None or not isinstance(p.get("callId"), str)
                    or p["callId"] in self.calls):
                raise ProtocolError("wrong or duplicate tool invocation")
            if self.actions == MAX_ACTIONS:
                raise ActionLimit("worker action budget exhausted")
            self.calls.add(p["callId"])
            self.actions += 1  # Reserved before any external operation.
            ok, output = await worker_call(self.worker, self.cwd, p.get("arguments"), self.output, self.actions)
            await self.send({
                "id": row["id"],
                "result": {"success": ok, "contentItems": [{"type": "inputText", "text": output}]},
            })
            return
        if p.get("threadId") != self.thread or self.thread is None:
            return
        if method == "turn/started":
            turn = p["turn"]["id"]
            if self.turn not in (None, turn):
                raise ProtocolError("unexpected extra turn")
            self.turn = turn
        elif method == "model/rerouted":
            raise ProtocolError("model rerouted; do not pool this trial")
        elif p.get("turnId") == self.turn and method in ("item/started", "item/completed"):
            item = p["item"]
            if item["type"] not in INERT_ITEMS:
                raise ProtocolError(f"unexpected item: {item['type']}")
            if method == "item/completed" and item["type"] == "agentMessage" and item.get("phase") == "final_answer":
                self.message = item["text"]
        elif method == "thread/tokenUsage/updated" and p.get("turnId") == self.turn:
            self.usage = p["tokenUsage"]["total"]
        elif method == "turn/completed":
            if p["turn"]["id"] != self.turn:
                raise ProtocolError("unexpected completed turn")
            self.completed = p["turn"]["status"]

    async def start_thread(self, model, effort, tier):
        await self.request("initialize", {
            "clientInfo": {"name": "thekernel-trial", "version": "0.1"},
            "capabilities": {"experimentalApi": True},
        })
        await self.send({"method": "initialized"})
        from inference.native_admission import account_kind
        if account_kind(await self.request("account/read", {"refreshToken": False})) != "chatgpt":
            raise ProtocolError("trial requires the already signed-in Codex account")
        # If it is not empty, refuse it rather than filtering only the tools
        # visible to this client. Managed config must also be checked at admission.
        mcp = await self.request("mcpServerStatus/list", {"limit": 1})
        if mcp["data"] or mcp.get("nextCursor"):
            raise ProtocolError("MCP servers are not allowed")
        started = await self.request("thread/start", {
            "ephemeral": True,
            "cwd": "/neutral",
            "environments": [],
            "dynamicTools": [TOOL_SPEC],
            "approvalPolicy": "never",
            "sandbox": "read-only",
            "allowProviderModelFallback": False,
            "model": model,
            "serviceTier": tier,
        })
        thread = started["thread"]
        if (started["model"] != model or started.get("serviceTier") != tier
                or started.get("reasoningEffort") != effort or started["instructionSources"]
                or thread.get("ephemeral") is not True or thread.get("environments") != []
                or thread["path"] is not None or thread["turns"] != []
                or thread["parentThreadId"] is not None or thread["forkedFromId"] is not None
                or thread["attachedToThreadId"] is not None or thread["sessionId"] != thread["id"]):
            raise ProtocolError("unexpected effective model, tier, environment, history, or instructions")
        self.thread = thread["id"]
        mcp = await self.request("mcpServerStatus/list", {"threadId": self.thread, "limit": 1})
        if mcp["data"] or mcp.get("nextCursor"):
            raise ProtocolError("thread inherited an MCP server")
        self.effective_settings = {"model": started["model"], "effort": started["reasoningEffort"],
                                   "tier": started["serviceTier"]}
        return started

    async def run(self, model, effort, tier, prompt):
        await self.start_thread(model, effort, tier)
        check_timing()
        # Once submission begins, failure to receive a turn ID is not proof
        # that inference did not start.
        self.turn_submitted = True
        result = await self.request("turn/start", {
            "threadId": self.thread, "environments": [],
            "effort": effort, "input": [{"type": "text", "text": prompt}],
        })
        if self.turn not in (None, result["turn"]["id"]):
            raise ProtocolError("turn identifier changed")
        self.turn = result["turn"]["id"]
        while self.completed is None:
            await self.handle(await self.read())


async def run(args, output):
    with (output / "prompt.txt").open("xb") as prompt:
        prompt.write(args.prompt_bytes)
    with (output / "app-server.stdout").open("xb") as stdout, (output / "app-server.stderr").open("x", encoding="utf-8") as stderr:
        return await run_logged(args, output, stdout, stderr)


async def run_logged(args, output, stdout, stderr):
    start = time.monotonic()
    proc = trial = None
    broker = AsyncExitStack()
    alarm = None
    reason = "admission_error"
    detail = None
    try:
        async with asyncio.timeout(WALL_SECONDS):
            check_timing()
            deadline = asyncio.get_running_loop().time() + WALL_SECONDS
            from inference.native_admission import isolated_app_server
            proc = await broker.enter_async_context(isolated_app_server(
                args.codex, args.catalog, args.codex_home, diagnostics=stderr))
            # Do not leave the inference process alive while a cancelled
            # worker is being reaped.
            alarm = asyncio.get_running_loop().call_at(deadline, kill, proc)
            trial = Trial(proc, args.worker, args.host_cwd, stdout, output)
            await monitor(trial.run(args.model, args.effort, args.tier, args.prompt_bytes.decode("utf-8")))
            if trial.completed != "completed":
                raise InfrastructureError(f"unexpected app-server turn status: {trial.completed}")
            reason = trial.completed
    except TimingError as e:
        reason = "infrastructure_invalid" if trial and trial.turn_submitted else "admission_deferred"
        detail = str(e)
    except ActionLimit:
        reason = "action_limit"
    except TimeoutError:
        reason = "wall_limit" if trial and trial.turn_submitted else "admission_error"
    except (ValueError, OSError, KeyError, TypeError, AttributeError) as e:
        reason = "infrastructure_invalid" if trial and trial.turn_submitted else "admission_error"
        detail = str(e)
    finally:
        elapsed = time.monotonic() - start
        if alarm is not None:
            alarm.cancel()
        try:
            await broker.aclose()
        except (ValueError, OSError, RuntimeError, TimeoutError, KeyError):
            reason = "infrastructure_invalid" if trial and trial.turn_submitted else "admission_error"
            detail = "sealed inference transport did not complete cleanly"
        finally:
            if proc is not None:
                if proc.returncode is None:
                    await stop(proc)
                if proc.returncode is not None:
                    (output / "app-server.exit").write_text(f"{proc.returncode}\n", encoding="ascii")
    if reason in ("completed", "action_limit", "wall_limit"):
        try:
            check_timing()
        except TimingError as e:
            reason, detail = "infrastructure_invalid", str(e)
    summary = json.dumps({
        "run_id": args.run_id,
        "attempt": args.attempt,
        "status": reason, "elapsed_seconds": elapsed,
        "participant_started": trial.turn_submitted if trial else False,
        "worker_actions": trial.actions if trial else 0,
        "reported_token_usage": trial.usage if trial else None,
        "usage_may_be_partial": reason != "completed" or trial is None or trial.usage is None,
        "self_report": trial.message if trial else None,
        "handler_status": handler_status(trial.message) if trial else None,
        "study": {"requested": requested_settings(args),
                  "effective": trial.effective_settings if trial else None,
                  "tool_schema": TOOL_SPEC, "budgets": BUDGETS},
        "error": detail,
    })
    (output / "summary.json").write_text(summary + "\n", encoding="utf-8")
    print(summary)
    return {"completed": 0, "admission_deferred": 75, "admission_error": 2,
            "infrastructure_invalid": 2}.get(reason, 1)


def absolute(path):
    result = Path(path)
    if not result.is_absolute():
        raise argparse.ArgumentTypeError("expected an absolute path")
    return result


def requested_settings(args):
    return {name: getattr(args, name) for name in MODEL_SETTINGS}


def validate_request(root, args):
    if requested_settings(args) != MODEL_SETTINGS:
        raise ValueError("model, effort and tier must match the single frozen study setting")
    prompt = load_study(root)
    if args.prompt.read_bytes() != prompt:
        raise ValueError("requested prompt bytes differ from protected _protocol/task.txt")
    return prompt


def frozen_slot_ids(root):
    rows = load_input(root / "_assignment/slots.json")["slots"]
    if (not isinstance(rows, list) or len(rows) != 10
            or not all(isinstance(row, dict) and row.keys() == {"id", "arm"}
                       and isinstance(row["id"], str) and ID.fullmatch(row["id"])
                       and row["arm"] in ("A", "C") for row in rows)
            or sum(row["arm"] == "A" for row in rows) != 5):
        raise ValueError("invalid frozen roster")
    ids = {row["id"] for row in rows}
    if len(ids) != 10:
        raise ValueError("duplicate frozen slot IDs")
    return ids


def replaceable(previous):
    rejection = previous / "shift-rejection.json"
    if rejection.is_file() and rejection.resolve() == rejection:
        slot = previous.parent.parent.name
        root = previous.parent.parent.parent
        evidence = Path(load_input(rejection)["raw"])
        if (evidence.resolve(strict=True) == evidence and evidence.parent ==
                root.parent / "continuation/implementation" / slot / previous.name):
            return (evidence / "guard.exit").read_bytes() == b"75\n" and not (evidence / ".accepted").exists()
    marker = previous / "evaluation/attempt.json"
    if os.path.lexists(marker):
        if marker.resolve() != marker or not marker.is_file():
            return False
        record = load_input(marker)
        return (isinstance(record, dict) and record.get("status") == "infrastructure_invalid"
                and isinstance(record.get("reason"), str) and bool(record["reason"].strip()))
    summary = previous / "implementation/summary.json"
    return summary.resolve() == summary and summary.is_file() and load_input(summary)["status"] in REPLACEABLE


@contextmanager
def reserve_attempt(root, args):
    if root.resolve() != root or args.run_id not in frozen_slot_ids(root) or args.attempt < 1:
        raise ValueError("expected a frozen slot ID and a positive attempt number")
    slot = root / args.run_id
    attempts = slot / "attempts"
    if attempts.resolve() != attempts:
        raise ValueError("attempt paths must not redirect through symlinks")
    slot.mkdir(mode=0o700, exist_ok=True)
    lock = slot / ".attempt.lock"
    if lock.resolve() != lock:
        raise ValueError("attempt lock must not redirect through a symlink")
    with lock.open("a") as locked:
        try:
            fcntl.flock(locked.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError as error:
            raise ValueError("another attempt is active in this slot") from error
        if os.path.lexists(slot / "evaluation"):
            raise ValueError("slot already has its selected evaluation")
        attempts.mkdir(mode=0o700, exist_ok=True)
        entries = sorted(attempts.iterdir(), key=lambda p: (len(p.name), p.name))
        if args.attempt != len(entries) + 1 or any(
            prior.name != f"{i:03d}" or prior.resolve() != prior or not prior.is_dir()
            for i, prior in enumerate(entries, 1)
        ):
            raise ValueError("attempt number must be the next exclusive sequence number")
        inputs = {name: str(getattr(args, name).resolve()) for name in ("worker", "host_cwd", "codex_home")}
        for prior in entries:
            if not replaceable(prior):
                raise ValueError("previous attempt does not have an infrastructure-invalid verdict")
            prior_inputs = load_input(prior / "controller-inputs.json")
            if any(prior_inputs[name] == value for name, value in inputs.items()):
                raise ValueError("retry needs fresh worker, neutral workspace and Codex home paths")
        directory = attempts / f"{args.attempt:03d}"
        directory.mkdir(mode=0o700)
        with (directory / "controller-inputs.json").open("x", encoding="utf-8") as file:
            json.dump(inputs, file)
            file.write("\n")
        output = directory / "implementation"
        output.mkdir(mode=0o700)
        yield output


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--allow-launch", action="store_true",
                   help="only after evaluator approval, host release and no-model admission")
    p.add_argument("--run-id", required=True, help="one opaque ID from the frozen allocation")
    p.add_argument("--attempt", required=True, type=int, help="next attempt number in the frozen slot (starts at 1)")
    p.add_argument("--prompt", required=True, type=absolute)
    p.add_argument("--model", required=True)
    p.add_argument("--effort", required=True, choices=("low", "medium", "high", "xhigh", "max"))
    p.add_argument("--tier", required=True)
    args = p.parse_args()
    if not args.allow_launch:
        p.error("launch is disabled; the worker and protocol must first be admitted")
    if not os.environ.get("ROUND4_GUARD_PID"):
        p.error("an implementation requires the outer study timing guard")
    if not ID.fullmatch(args.run_id):
        p.error("invalid run ID")
    try:
        check_timing()  # No attempt is allocated while busy.
        args.prompt_bytes = validate_request(RESULT_ROOT, args)
        from subject_admission import configure
        configure(RESULT_ROOT, args)
        with reserve_attempt(RESULT_ROOT, args) as output:
            args.host_cwd.parent.mkdir(mode=0o700, parents=True)
            for path in (args.host_cwd, args.codex_home):
                path.mkdir(mode=0o700)
            return asyncio.run(run(args, output))
    except TimingError as error:
        p.exit(75, f"controller deferred before starting participant: {error}\n")
    except (OSError, ValueError, KeyError, TypeError) as error:
        p.exit(2, f"controller: {error}\n")


if __name__ == "__main__":
    raise SystemExit(main())
