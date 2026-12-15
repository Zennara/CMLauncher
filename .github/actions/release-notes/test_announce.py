import unittest
from unittest.mock import patch, Mock
import json
import announce as a


REPO = "Zennara/CMLauncher"
TAG = "v0.3.0-alpha"
BODY = "Play with a controller.\n\n## Full Changelog\n### Controls\n- Press **Start** to play."
RELEASE = dict(tag_name=TAG, id=1, draft=False, body=BODY)
EVENT = dict(action="published", release=RELEASE)
SHA = "1" * 40


class Notes(unittest.TestCase):
    def test_format(self):
        a.validate(BODY.replace("\n\n", "\n> Update first.\n\n"))
        for bad in ("", BODY + "\n\n", BODY + " [confirm]", BODY + "a" * 4096,
                    BODY.replace("\n\n", "\n"), BODY.replace("### Controls", "### Empty\n### Controls"),
                    BODY + "\n### Bug Fixes\n- Fixed it.\n### Other\n- More.",
                    BODY.replace("\n-", "\n\n-"), BODY.replace("- Press", "Press")):
            with self.subTest(bad=bad[:40]), self.assertRaises(ValueError):
                a.validate(bad)

    def test_payload(self):
        for suffix, color in [("-alpha.2", 0xFFFF00), ("-beta", 0xFFA500),
                              ("-rc.1", 0xFF0000), ("", 0x649EC6)]:
            tag = "v1.2.3" + suffix
            body = BODY.replace("\n", "\r\n")
            msg = a.payload(REPO, tag, body)
            self.assertEqual(msg["username"], "CMLauncher " + tag)
            self.assertEqual(msg["embeds"], [{"description": body, "color": color}])
            self.assertEqual(msg["allowed_mentions"]["parse"], [])
            self.assertTrue(msg["avatar_url"].endswith("/cmlauncher.png"))
        stable = a.payload(REPO, "v1.0.1.18", BODY)
        self.assertEqual(stable["embeds"][0]["color"], 0x649EC6)
        redux = a.payload("Zennara/CMZ-Redux-Releases", TAG, BODY)
        self.assertEqual(redux["username"], "CMZ Redux " + TAG)
        self.assertTrue(redux["avatar_url"].endswith("/cmz-redux.png"))
        for repo, tag in [("Zennara/CMZ-Redux", TAG), (REPO, "v1.0.0-dev")]:
            with self.assertRaises(ValueError):
                a.payload(repo, tag, BODY)

    @patch("announce.http.client.HTTPSConnection")
    def test_thread(self, connect):
        connection = connect.return_value
        connection.getresponse.return_value = Mock(status=200, read=lambda: b'{"channel_id":"42","id":"3"}')
        msg = a.payload(REPO, TAG, BODY)
        a.deliver(("/mock", "42"), msg)
        args = connection.request.call_args.args
        self.assertEqual(args[:2], ("POST", "/mock?thread_id=42&wait=true"))
        self.assertEqual(json.loads(args[2]), msg)
        with self.assertRaises(RuntimeError):
            a.deliver(("/mock", "43"), msg)

    @patch("announce.deliver")
    @patch("announce.github", return_value=[RELEASE])
    def test_read_only(self, api, send):
        a.process(REPO, "release", dict(EVENT, action="edited"), SHA)
        a.process(REPO, "release", dict(EVENT, release=dict(RELEASE, draft=True)), SHA)
        api.assert_not_called()
        a.process(REPO, "workflow_dispatch", {"inputs": {"tag": TAG}}, SHA)
        api.assert_called_once_with(REPO, "releases/tags/" + TAG)
        with self.assertRaises(ValueError):
            a.process(REPO, "release", dict(EVENT, release=dict(RELEASE, body="stale")), SHA)
        send.assert_not_called()

    @patch("announce.destination", return_value=("/mock", "42"))
    @patch("announce.deliver")
    @patch("announce.github")
    def test_publish(self, api, send, target):
        api.side_effect = [[RELEASE], [[]], {}, {}]
        a.process(REPO, "release", EVENT, SHA)
        send.assert_called_once_with(target.return_value, a.payload(REPO, TAG, BODY))
        self.assertEqual([c.args[2]["state"] for c in api.call_args_list[2:]], ["pending", "success"])

    @patch("announce.deliver")
    @patch("announce.github")
    def test_rerun(self, api, send):
        for state in ("success", "pending"):
            api.side_effect = [[RELEASE], [[], [dict(state=state, context="discord/release/" + TAG)]]]
            if state == "pending":
                with self.assertRaises(RuntimeError):
                    a.process(REPO, "release", EVENT, SHA)
            else:
                a.process(REPO, "release", EVENT, SHA)
        send.assert_not_called()
