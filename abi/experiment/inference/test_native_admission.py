"""No-account unit tests for the private inference admission control."""
import asyncio
import copy
import unittest

from native_admission import (
    DESTINATION, Egress, MODEL, _close_scope, account_kind, denied_kind, native_error,
    restricted_catalog, valid_connect,
)


class AdmissionTests(unittest.TestCase):
    def test_connector_does_not_forward_paths_headers_or_other_destinations(self):
        self.assertTrue(valid_connect(b"CONNECT " + DESTINATION + b" HTTP/1.1\r\n"
                                      b"Host: " + DESTINATION + b"\r\n\r\n"))
        self.assertTrue(valid_connect(b"CONNECT " + DESTINATION + b" HTTP/1.1\r\n"
                                      b"Host: " + DESTINATION + b"\r\n"
                                      b"Proxy-Connection: Keep-Alive\r\n\r\n"))
        for request in (
            b"GET / HTTP/1.1\r\n\r\n",
            b"CONNECT chatgpt.com:80 HTTP/1.1\r\n\r\n",
            b"CONNECT auth.openai.com:443 HTTP/1.1\r\n\r\n",
            b"CONNECT chatgpt.com:443/something HTTP/1.1\r\n\r\n",
            b"CONNECT chatgpt.com:443 HTTP/1.1\r\nHost: local:443\r\n\r\n",
            b"CONNECT chatgpt.com:443 HTTP/1.1\r\nProxy-Connection: upgrade\r\n\r\n",
            b"CONNECT chatgpt.com:443 HTTP/1.1\r\nProxy-Authorization: ignored\r\n\r\n",
            b"CONNECT chatgpt.com:443 HTTP/1.1\r\nAuthorization: ignored\r\n\r\n",
            b"CONNECT chatgpt.com:443 HTTP/1.1\r\n\r\nextra",
        ):
            with self.subTest(request=request):
                self.assertFalse(valid_connect(request))

    def test_diagnostics_emit_only_fixed_classes(self):
        self.assertEqual(denied_kind(b"CONNECT auth.openai.com:443 HTTP/1.1\r\n\r\n"), "openai_auth")
        self.assertEqual(denied_kind(b"CONNECT private.invalid:443 HTTP/1.1\r\n\r\n"), "other_authority")
        self.assertEqual(native_error({
            "message": "fake secret-bearing stream message",
            "codexErrorInfo": {"responseStreamConnectionFailed": {"httpStatusCode": 403}},
        }), {"kind": "responseStreamConnectionFailed", "http_status": 403, "transport_class": "transport"})
        self.assertEqual(native_error({"codexErrorInfo": {"private": {"httpStatusCode": 299}}}),
                         {"kind": "other", "http_status": None, "transport_class": None})

    def test_overlay_only_changes_tool_metadata(self):
        row = {"slug": MODEL, "tool_mode": "code_mode_only", "shell_type": "unified_exec",
               "apply_patch_tool_type": "freeform", "experimental_supported_tools": ["clock"],
               "use_responses_lite": True, "max_context_window": 10, "base_instructions": "unchanged",
               "required_access_programs": ["test value"]}
        original = {"models": [row, {"slug": "not-the-subject-model"}]}
        before = copy.deepcopy(original)
        result = restricted_catalog(original)
        self.assertEqual(original, before)
        self.assertEqual(result["models"], [row | {"tool_mode": "direct", "shell_type": "disabled",
                                                   "apply_patch_tool_type": None,
                                                   "experimental_supported_tools": []}])
        with self.assertRaises(ValueError):
            restricted_catalog({"models": []})
        with self.assertRaises(ValueError):
            restricted_catalog({"models": [row, row]})

    def test_account_result_only_returns_type(self):
        self.assertEqual(account_kind({"account": {"type": "chatgpt", "email": "private"}}), "chatgpt")
        for result in ({"account": None}, {"account": {"type": "apiKey"}}, {}):
            with self.assertRaises(ValueError):
                account_kind(result)


class CleanupTests(unittest.IsolatedAsyncioTestCase):
    async def test_reporting_failure_does_not_skip_forced_reap_or_proxy_cleanup(self):
        class FailingDiagnostics:
            def write(self, _):
                raise OSError("synthetic write failure")

        class Process:
            returncode = None
            terminated = killed = reaped = False

            def terminate(self):
                self.terminated = True

            def kill(self):
                self.killed = True

            async def wait(self):
                if not self.killed:
                    raise TimeoutError("synthetic termination timeout")
                self.reaped = True

        process = Process()
        egress = Egress()
        relay = asyncio.create_task(asyncio.sleep(60))
        egress.tasks.add(relay)
        with self.assertRaises(OSError):
            await _close_scope(process, egress, FailingDiagnostics())
        self.assertTrue(process.terminated and process.killed and process.reaped)
        self.assertTrue(relay.cancelled())


if __name__ == "__main__":
    unittest.main()
