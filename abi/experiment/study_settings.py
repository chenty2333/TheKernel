"""The single preregistered controller/worker contract, evaluator only."""

import json
import stat

from score import load_input


SETTINGS_FILE = "settings-continuation.json"
MODEL_SETTINGS = {"model": "gpt-6.2-astra", "effort": "xhigh", "tier": "default"}
TOOL_SPEC = {
    "type": "function",
    "name": "trial_worker",
    "description": (
        "Run one command in the isolated development workspace (action=shell), "
        "submit one standalone C program to the protected Linux guest (action=linux), "
        "or run the fixed full product build with a longer deadline (action=build, body=\"\"). "
        "All shell file operations and local commits use this tool."
    ),
    "inputSchema": {
        "type": "object",
        "properties": {
            "action": {"type": "string", "enum": ["shell", "linux", "build"]},
            "body": {"type": "string"},
        },
        "required": ["action", "body"],
        "additionalProperties": False,
    },
}
BUDGETS = {
    "wall_seconds": 45 * 60,
    "turns": 1,
    "worker_actions": 96,
    "input_bytes": 16 * 1024,
    "worker_raw_output_bytes": 30 * 1024,
    "controller_output_bytes": 32 * 1024,
    "app_server_protocol_bytes": 2 * 1024 * 1024,
    "ordinary_action": {"controller_seconds": 120, "outer_seconds": 105,
                        "sandbox_seconds": 90, "cpu_seconds": 105},
    "build_action": {"controller_seconds": 945, "outer_seconds": 930,
                     "sandbox_seconds": 900, "cpu_seconds": 600},
}
STUDY_SETTINGS = {**MODEL_SETTINGS, "tool_schema": TOOL_SPEC, "budgets": BUDGETS}


def same_json(left, right):
    # Equality must distinguish JSON booleans, numbers and strings.
    return json.dumps(left, sort_keys=True) == json.dumps(right, sort_keys=True)


def protected_file(path):
    if path.resolve(strict=True) != path:
        raise ValueError(f"redirected frozen study file: {path.name}")
    mode = path.lstat().st_mode
    if not stat.S_ISREG(mode) or mode & 0o222:
        raise ValueError(f"frozen study file must be ordinary and write-closed: {path.name}")
    return path


def load_study(root):
    directory = root / "_protocol"
    if not same_json(load_input(protected_file(directory / SETTINGS_FILE)), STUDY_SETTINGS):
        raise ValueError("frozen study settings differ from the controller/worker contract")
    task = protected_file(directory / "task.txt").read_bytes()
    if not task.decode("utf-8").strip():
        raise ValueError("missing frozen task prompt")
    return task
