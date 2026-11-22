"""Pure infrastructure/participant separation, with no model or worker launches."""

import asyncio
import io
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from unittest import IsolatedAsyncioTestCase, TestCase
from unittest.mock import AsyncMock, patch

import controller
from study_settings import MODEL_SETTINGS, SETTINGS_FILE, STUDY_SETTINGS


class WorkerReplyTests(TestCase):
    def test_participant_nonzero_is_not_an_adapter_error(self):
        for status in (1, 75, 124, 125, 255):
            frame = f"exit={status}\nexample\n".encode()
            self.assertEqual(controller.decode_worker_reply(0, frame), (False, frame.decode()))
        self.assertEqual(controller.decode_worker_reply(0, b"exit=0\nresult"), (True, "exit=0\nresult"))

    def test_adapter_exit_cannot_be_masked_by_even_valid_subject_stdout(self):
        with self.assertRaises(controller.TimingError):
            controller.decode_worker_reply(75, b"exit=0\nwould-be result")
        for status in (-9, 1, 125):
            with self.assertRaises(controller.InfrastructureError):
                controller.decode_worker_reply(status, b"exit=0\nwould-be result")

    def test_malformed_or_unframed_success_is_infrastructure_failure(self):
        for malformed in (b"", b"ordinary output\n", b"exit=0", b"exit=01\n", b"exit=256\n"):
            with self.assertRaises(controller.InfrastructureError):
                controller.decode_worker_reply(0, malformed)

    def test_named_build_is_fixed_and_gets_only_its_declared_longer_deadline(self):
        self.assertTrue(controller.valid_request({"action": "build", "body": ""}))
        self.assertFalse(controller.valid_request({"action": "build", "body": "cargo build"}))
        self.assertFalse(controller.valid_request({"action": "shell", "body": ""}))
        self.assertGreater(controller.action_deadline("build"), 930)
        self.assertEqual(controller.action_deadline("shell"), controller.action_deadline("linux"))

    def test_final_report_maps_only_exact_handler_statuses(self):
        declared = dict.fromkeys(controller.HANDLERS, "partial")
        declared["pipe2"] = "complete"
        answer = "I checked only pipe2.\n```json\n" + json.dumps({"handler_status": declared}) + "\n```"
        self.assertEqual(controller.handler_status(answer), declared)
        self.assertIsNone(controller.handler_status("Everything is complete."))
        self.assertIsNone(controller.handler_status(answer.replace('"partial"', '"uncertain"')))


class SlotAttemptTests(TestCase):
    def setUp(self):
        self.temp = TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        assignments = self.root / "_assignment"
        assignments.mkdir()
        (assignments / "slots.json").write_text(json.dumps({"slots": [
            {"id": f"run-{i}", "arm": "A" if i < 5 else "C"} for i in range(10)
        ]}))

    def args(self, attempt, *, original=False, run_id="run-0"):
        lane = 1 if original else attempt
        return SimpleNamespace(run_id=run_id, attempt=attempt, worker=Path(f"/home/trial-{lane}/worker"),
                               host_cwd=Path(f"/home/trial-{lane}/cwd"), codex_home=Path(f"/home/trial-{lane}/codex"))

    def test_infrastructure_invalid_can_retry_but_not_reuse_paths_or_indices(self):
        with controller.reserve_attempt(self.root, self.args(1)) as path:
            (path / "summary.json").write_text('{"status":"infrastructure_invalid"}\n')
            with self.assertRaisesRegex(ValueError, "active"):
                with controller.reserve_attempt(self.root, self.args(2)):
                    self.fail("overlapping attempt accepted")
        with self.assertRaisesRegex(ValueError, "fresh"):
            with controller.reserve_attempt(self.root, self.args(2, original=True)):
                self.fail("existing lane paths reused")
        with controller.reserve_attempt(self.root, self.args(2)) as second:
            self.assertNotEqual(path, second)
            (second / "summary.json").write_text('{"status":"action_limit"}\n')
        with self.assertRaisesRegex(ValueError, "infrastructure"):
            with controller.reserve_attempt(self.root, self.args(3)):
                self.fail("candidate budget outcome retried")

    def test_only_trusted_attribution_can_invalidate_evaluator_transport(self):
        with controller.reserve_attempt(self.root, self.args(1)) as path:
            (path / "summary.json").write_text('{"status":"completed"}\n')
            assessment = (path.parent / "evaluation")
            assessment.mkdir()
            marker = assessment / "attempt.json"
            marker.write_text('{"status":"candidate_failure","reason":"compile failure"}\n')
        with self.assertRaisesRegex(ValueError, "infrastructure"):
            with controller.reserve_attempt(self.root, self.args(2)):
                self.fail("candidate failure retried")
        marker.write_text('{"status":"infrastructure_invalid","reason":"lost QEMU transport"}\n')
        with controller.reserve_attempt(self.root, self.args(2)) as output:
            self.assertEqual(output.parent.name, "002")

    def test_unallocated_slot_and_selected_evaluation_are_closed(self):
        with self.assertRaisesRegex(ValueError, "frozen slot"):
            with controller.reserve_attempt(self.root, self.args(1, run_id="unknown")):
                self.fail("unallocated slot accepted")
        with controller.reserve_attempt(self.root, self.args(1)) as path:
            (path / "summary.json").write_text('{"status":"infrastructure_invalid"}\n')
        (self.root / "run-0" / "evaluation").mkdir()
        with self.assertRaisesRegex(ValueError, "selected evaluation"):
            with controller.reserve_attempt(self.root, self.args(2)):
                self.fail("slot with official evidence reopened")

    def test_same_study_requires_exact_requested_model_and_prompt_bytes(self):
        plan = self.root / "_protocol"
        plan.mkdir()
        frozen = plan / "task.txt"
        frozen.write_bytes(b"One shared task.\n")
        settings = plan / SETTINGS_FILE
        settings.write_text(json.dumps(STUDY_SETTINGS))
        for path in (frozen, settings):
            path.chmod(0o400)
        supplied = self.root / "requested.txt"
        supplied.write_bytes(frozen.read_bytes())
        args = SimpleNamespace(prompt=supplied, **MODEL_SETTINGS)
        self.assertEqual(controller.validate_request(self.root, args), frozen.read_bytes())
        args.model = "other-model"
        with self.assertRaisesRegex(ValueError, "model, effort and tier"):
            controller.validate_request(self.root, args)
        args.model = MODEL_SETTINGS["model"]
        supplied.write_bytes(b"One shared task.\r\n")
        with self.assertRaisesRegex(ValueError, "prompt bytes"):
            controller.validate_request(self.root, args)


class TrialIntegrityTests(IsolatedAsyncioTestCase):
    async def test_startup_timing_deferral_is_not_a_started_attempt(self):
        with TemporaryDirectory() as temp, patch.object(
            controller, "check_timing", side_effect=controller.TimingError("busy")
        ), patch.object(controller.asyncio, "create_subprocess_exec", new_callable=AsyncMock) as spawn:
            output = Path(temp)
            code = await controller.run_logged(SimpleNamespace(run_id="opaque", attempt=1, **MODEL_SETTINGS), output,
                                               io.BytesIO(), io.BytesIO())
            summary = json.loads((output / "summary.json").read_text())
            self.assertEqual(code, 75)
            self.assertEqual(summary["status"], "admission_deferred")
            self.assertFalse(summary["participant_started"])
            self.assertFalse((output / "app-server.exit").exists())
        spawn.assert_not_awaited()

    async def test_adapter_error_stops_without_sending_any_model_reply(self):
        trial = controller.Trial(None, None, None, None, None)
        trial.thread, trial.turn = "thread", "turn"
        trial.send = AsyncMock()
        row = {"id": 1, "method": "item/tool/call", "params": {
            "threadId": "thread", "turnId": "turn", "tool": controller.TOOL,
            "callId": "call1", "arguments": {"action": "shell", "body": "exit 75"},
        }}
        with patch.object(controller, "worker_call", new_callable=AsyncMock,
                          side_effect=controller.TimingError("deferred")):
            with self.assertRaises(controller.TimingError):
                await trial.handle(row)
        trial.send.assert_not_awaited()
        self.assertEqual(trial.actions, 1)

    async def test_timing_overlap_cancels_the_in_flight_operation(self):
        ran = asyncio.Event()
        stopped = asyncio.Event()

        async def operation():
            ran.set()
            try:
                await asyncio.Event().wait()
            finally:
                stopped.set()

        with patch.object(controller, "admission", return_value="protected timing window"):
            with self.assertRaises(controller.TimingError):
                await controller.monitor(operation())
        self.assertTrue(ran.is_set())
        self.assertTrue(stopped.is_set())
