"""Idle action text must not echo into the next turn's packet.

On 2026-12-21 one quiet idle sentence ("stays quiet in her own room and
lets the moment pass without manufacturing work") was carried verbatim
in `recent` and copied by twelve consecutive idle workers. What she
*chose* still carries — the behavior choice becomes a plain sentence —
but an idle turn's own wording does not.
"""
import unittest

from scripts.golem_loop_modules.projection import _plain_recent, compact_recent_events

CANNED = "She stays quiet in her own room and lets the moment pass without manufacturing work."


def entry(kind, action):
    return {"event": {"id": f"{kind}:1", "kind": kind},
            "decision": {"action": action, "outcome": "Nothing changed.",
                         "behavior": {"choice": "inactive"}},
            "behavior_resolution": {"status": "inactive"},
            "status": "resolved", "at": "2026-12-21T22:00:00+00:00"}


class TestIdleRecentEcho(unittest.TestCase):
    def test_compact_recent_drops_idle_action_and_outcome(self):
        (item,) = compact_recent_events([entry("idle", CANNED)])
        self.assertNotIn("action", item)
        self.assertNotIn("outcome", item)
        self.assertEqual(item["behavior"]["choice"], "inactive")

    def test_compact_recent_keeps_conversation_action(self):
        (item,) = compact_recent_events([entry("incoming", "She laughs.")])
        self.assertEqual(item["action"], "She laughs.")

    def test_plain_recent_strips_idle_wording_but_keeps_the_choice(self):
        (plain,) = _plain_recent([{"kind": "idle", "action": CANNED,
                                   "outcome": "Nothing changed.",
                                   "behavior": {"choice": "inactive"}}])
        self.assertNotIn("action", plain)
        self.assertNotIn("outcome", plain)
        self.assertEqual(plain["what_you_chose"], "You chose to do nothing with that moment.")

    def test_plain_recent_keeps_conversation_wording(self):
        (plain,) = _plain_recent([{"kind": "incoming", "action": "She laughs."}])
        self.assertEqual(plain["action"], "She laughs.")


if __name__ == "__main__":
    unittest.main()
