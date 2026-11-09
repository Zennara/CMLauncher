"""Protocol-only retry and secret-log checks; never opens the credential vault."""
import contextlib
import importlib.util
import io
import json
from pathlib import Path
import queue
import sys
import types
import unittest
from unittest.mock import patch

sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("download_history", Path(__file__).with_name("download-history.py"))
history = importlib.util.module_from_spec(spec)
spec.loader.exec_module(history)


def fixture(events):
    helper = history.Helper.__new__(history.Helper)
    helper.counter = 0
    helper.process = types.SimpleNamespace(stdin=io.StringIO())
    helper.events = queue.Queue()
    for index, event in enumerate(events, 1):
        helper.events.put(dict(id=str(index), **event))
    return helper


class ProtocolTests(unittest.TestCase):
    def test_temporary_http_failures_retry_only_three_times(self):
        event = dict(type="error", message="Steam CDN chunk request failed (HTTP 503).")
        helper = fixture([event] * 4)
        with patch.object(history.time, "sleep"), contextlib.redirect_stdout(io.StringIO()):
            with self.assertRaisesRegex(RuntimeError, "HTTP 503"):
                helper.request("download", manifest_id="123")
        requests = [json.loads(line) for line in helper.process.stdin.getvalue().splitlines()]
        self.assertEqual(len(requests), 4)
        self.assertTrue(all(r["manifest_id"] == "123" for r in requests))

    def test_completion_race_retry_preserves_request_and_finishes(self):
        helper = fixture([dict(type="error", message="Another Steam operation is active."),
                          dict(type="complete", operation="download")])
        with patch.object(history.time, "sleep"):
            helper.request("download", manifest_id="456", reuse_sources=["source"])
        requests = [json.loads(line) for line in helper.process.stdin.getvalue().splitlines()]
        self.assertEqual([r["id"] for r in requests], ["1", "2"])
        self.assertEqual(requests[1]["reuse_sources"], ["source"])

    def test_login_payload_and_unrecognized_errors_are_not_logged(self):
        secret = "FAKE-SESSION-ONLY-FOR-TEST"
        helper = fixture([dict(type="complete", operation="login", refresh_token=secret)])
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            helper.request("login_refresh", username="test", refresh_token=secret)
        self.assertNotIn(secret, output.getvalue())
        helper = fixture([dict(type="error", message="Unexpected payload " + secret)])
        with self.assertRaises(RuntimeError) as error:
            helper.request("login_refresh", username="test", refresh_token=secret)
        self.assertNotIn(secret, str(error.exception))
        self.assertEqual(helper.counter, 1)


if __name__ == "__main__":
    unittest.main()
