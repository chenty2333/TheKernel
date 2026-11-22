import asyncio
import io
import json
from pathlib import Path
import tempfile
import unittest
from types import SimpleNamespace

from controller import Trial
from study_settings import MODEL_SETTINGS
from subject_admission import ACCEPTED, broker_controls


class AdmissionTests(unittest.TestCase):
    def test_host_login_metadata_never_enters_paper_record(self):
        class Reader:
            async def readline(self):
                return b'{"id":5,"result":{"account":{"type":"chatgpt","email":"sentinel@example.invalid"}}}\n'
        log = io.BytesIO()
        trial = Trial(SimpleNamespace(stdout=Reader()), None, None, log, None)
        trial.private_account_query = 5
        private = asyncio.run(trial.read())
        self.assertEqual(private["result"]["account"]["type"], "chatgpt")
        self.assertNotIn(b"sentinel", log.getvalue())
        self.assertIsNone(trial.private_account_query)

    def test_real_account_and_action_and_clean_egress_required(self):
        with tempfile.TemporaryDirectory() as temp:
            d = Path(temp)
            for name in ("final-transport", "final-neutral", "final-neutral-worker"):
                (d / f"{name}.accepted").write_bytes(ACCEPTED)
            (d / "final-transport.exit").write_text("0\n")
            (d / "final-transport.stdout").write_text(
                "direct_egress_blocked=true forbidden_connect_blocked=true auth_not_mounted=true\n")
            for name, calls in (("final-neutral", 0), ("final-neutral-worker", 1)):
                (d / f"{name}.exit").write_text("0\n")
                rows = ["account_type=chatgpt", json.dumps({**MODEL_SETTINGS, "ephemeral": True,
                       "neutral_worker_advertised": bool(calls)}), json.dumps({"status": "completed",
                       "nonce_matched": True, "mock_worker_calls": calls, "command_dispatches": 0,
                       "usage": {"totalTokens": 1}}), json.dumps({"upstream_attempts": 1,
                       "denied": 0, "upstream_errors": 0})]
                (d / f"{name}.stdout").write_text("\n".join(rows))
            broker_controls(d)
            path = d / "final-neutral-worker.stdout"
            original = path.read_text()
            for a, b in (("type=chatgpt", "type=api"), ('"denied": 0', '"denied": 1'),
                         ('"mock_worker_calls": 1','"mock_worker_calls": 0')):
                path.write_text(original.replace(a,b))
                with self.assertRaises(ValueError):
                    broker_controls(d)
