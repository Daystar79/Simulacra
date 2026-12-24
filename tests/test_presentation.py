"""Tests for deterministic rendering of structured character presentation."""

import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))

from golem_loop_modules.lifecycle import render_presentation  # noqa: E402
from golem_loop_modules.projection import _plain_pattern, repeated_reply_pattern  # noqa: E402


class TestRenderPresentation(unittest.TestCase):
    def test_speech_keeps_paragraph_breaks(self):
        rendered = render_presentation({
            "does": "She sets her mug down.",
            "emotion": "Her eyes stay on him.",
            "says": "First thought.\n\nSecond thought, after a breath.\n\nThird.",
        })
        self.assertEqual(
            rendered,
            "*She sets her mug down.*\n*Her eyes stay on him.*\n\n"
            "First thought.\n\nSecond thought, after a breath.\n\nThird.",
        )

    def test_legacy_feels_alias_still_renders(self):
        rendered = render_presentation({"feels": "Her eyes stay on him.", "says": "Hi."})
        self.assertEqual(rendered, "*Her eyes stay on him.*\n\nHi.")

    def test_unknown_presentation_field_is_rejected(self):
        with self.assertRaises(ValueError):
            render_presentation({"mood": "Happy."})

    def test_speech_spacing_is_normalized_not_flattened(self):
        rendered = render_presentation({
            "says": "  One.  \r\n\r\n\r\n\r\nTwo.\n",
        })
        self.assertEqual(rendered, "One.\n\nTwo.")

    def test_opening_beats_stay_one_line_each(self):
        with self.assertRaises(ValueError):
            render_presentation({"does": "She stands.\nShe crosses the room.", "says": "Hi."})

    def test_silence_renders_only_the_beats(self):
        self.assertEqual(
            render_presentation({"does": "She shakes her head."}),
            "*She shakes her head.*",
        )

    def test_repeated_voice_label_is_detected_even_with_different_actions(self):
        replies = ["*She sets the mug down.*\n*Her voice is soft.*\n\nCome sit.",
                   "*She stretches out her hand.*\n*Her voice sounds tired.*\n\nI missed you."]
        pattern = repeated_reply_pattern([{"decision": {"reply": reply}} for reply in replies])
        self.assertFalse(pattern["repeated_opener"])
        self.assertTrue(pattern["repeated_voice_label"])
        guidance = _plain_pattern("recent_reply_pattern", pattern)["what_to_watch"]
        self.assertIn("words carry their own delivery", guidance)
        self.assertNotIn("Her voice sounds tired", guidance)


if __name__ == "__main__":
    unittest.main()
