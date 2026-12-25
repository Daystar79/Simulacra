"""Voice enforcement must fail loud when rules_index.yaml is broken."""
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

from scripts import golem_voice


class VoiceFailSafeTests(unittest.TestCase):
    def setUp(self):
        golem_voice._RULES_CACHE = None

    def tearDown(self):
        golem_voice._RULES_CACHE = None

    def test_missing_rules_file_raises(self):
        with self.assertRaises(FileNotFoundError):
            golem_voice.load_rules_index(Path("/nonexistent/rules_index.yaml"))

    def test_corrupt_yaml_raises(self):
        with TemporaryDirectory() as tmp:
            bad = Path(tmp) / "rules.yaml"
            bad.write_text("{{{not valid yaml: [unclosed")
            with self.assertRaises(ValueError):
                golem_voice.load_rules_index(bad)

    def test_non_dict_yaml_raises(self):
        with TemporaryDirectory() as tmp:
            bad = Path(tmp) / "rules.yaml"
            bad.write_text("- just\n- a\n- list\n")
            with self.assertRaises(ValueError):
                golem_voice.load_rules_index(bad)

    def test_valid_file_loads(self):
        with TemporaryDirectory() as tmp:
            good = Path(tmp) / "rules.yaml"
            good.write_text("system_integrity:\n  hard_bans:\n    psychological_labels: [trauma]\n")
            result = golem_voice.load_rules_index(good)
            self.assertIsInstance(result, dict)
            self.assertIn("system_integrity", result)

    def test_banned_lists_propagates_error(self):
        """_rules_banned_lists must not silently fall back when rules are broken."""
        from unittest.mock import patch
        with TemporaryDirectory() as tmp:
            bad = Path(tmp) / "rules.yaml"
            bad.write_text("{{{broken")
            with patch.object(golem_voice, "load_rules_index", side_effect=ValueError("broken rules")):
                with self.assertRaises(ValueError):
                    golem_voice._rules_banned_lists()


if __name__ == "__main__":
    unittest.main()
