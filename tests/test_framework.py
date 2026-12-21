#!/usr/bin/env python3
"""Comprehensive test suite for Simulacra framework and tooling."""

from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import yaml

# Setup paths
ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))
sys.path.insert(0, str(ROOT / "scripts"))
sys.path.insert(0, str(ROOT / "Framework"))

from scripts.validate_state import validate, load_json, main as validate_main, DEFAULT_SCHEMA, EXAMPLE
from Framework.linter import audit_file, SYSTEM_LEAKS_PATTERNS, BANNED_PHRASES_PATTERNS, _load_rules_index, RULES_INDEX_PATH
import deploy_framework


class TestPsychosomaticStateValidation(unittest.TestCase):
    def test_invalid_sleep_stage_and_somatic_telemetry_report_errors(self):
        snapshot = load_json(EXAMPLE)
        snapshot["autonomic_state"].update(
            sleep_stage="invalid", somatic_map={"palm": {"warmth": -5}}, polyvagal_mode=[],
        )
        errors = validate(snapshot, load_json(DEFAULT_SCHEMA))
        for path in ("sleep_stage", "somatic_map.palm.warmth", "polyvagal_mode"):
            self.assertTrue(any(f"autonomic_state.{path}:" in error for error in errors), errors)

    """Test psychosomatic state JSON schema validation."""

    def setUp(self):
        self.schema = load_json(DEFAULT_SCHEMA)
        self.valid_state = load_json(EXAMPLE)

    def test_example_state_is_valid(self):
        errors = validate(self.valid_state, self.schema)
        self.assertEqual(errors, [], f"Example state should have 0 errors, got: {errors}")

    def test_distress_fields_and_legacy_pain(self):
        auto = self.valid_state["autonomic_state"]
        auto["emotional_distress_tolerance"] = 101
        errors = validate(self.valid_state, self.schema)
        self.assertTrue(any("emotional_distress_tolerance" in error for error in errors))

        for key in (
            "physical_pain",
            "emotional_distress",
            "physical_pain_tolerance",
            "emotional_distress_tolerance",
        ):
            del auto[key]
        self.assertTrue(validate(self.valid_state, self.schema))
        auto["pain"] = 20
        self.assertEqual(validate(self.valid_state, self.schema), [])

    def test_missing_required_top_level_key(self):
        state = dict(self.valid_state)
        del state["autonomic_state"]
        errors = validate(state, self.schema)
        self.assertTrue(any("missing required key 'autonomic_state'" in e for e in errors))

    def test_scale_bounds(self):
        state = json.loads(json.dumps(self.valid_state))
        state["autonomic_state"]["stress"] = 105
        errors = validate(state, self.schema)
        self.assertTrue(any("105 out of range 0–100" in e for e in errors))

        state["autonomic_state"]["stress"] = -5
        errors = validate(state, self.schema)
        self.assertTrue(any("-5 out of range 0–100" in e for e in errors))

    def test_polyvagal_and_cognitive_regime_enums(self):
        state = json.loads(json.dumps(self.valid_state))
        state["autonomic_state"]["polyvagal_mode"] = "invalid_mode"
        state["autonomic_state"]["cognitive_regime"] = "hyper_mode"
        errors = validate(state, self.schema)
        self.assertTrue(any("polyvagal_mode: invalid value 'invalid_mode'" in e for e in errors))
        self.assertTrue(any("cognitive_regime: invalid value 'hyper_mode'" in e for e in errors))

    def test_primary_somatic_zones_multi_zone_rule(self):
        state = json.loads(json.dumps(self.valid_state))
        state["autonomic_state"]["primary_somatic_zones"] = ["Z1_Cranial_Ocular"]
        errors = validate(state, self.schema)
        self.assertTrue(any("requires at least 2 items" in e for e in errors))

        state["autonomic_state"]["primary_somatic_zones"] = ["Z1_Cranial_Ocular", "Unknown_Zone"]
        errors = validate(state, self.schema)
        self.assertTrue(any("invalid value 'Unknown_Zone'" in e for e in errors))

    def test_defense_posture_and_bias_state(self):
        state = json.loads(json.dumps(self.valid_state))
        state["subconscious_bias"]["bias_state"] = "INVALID_STATE"
        state["subconscious_bias"]["defense_posture"] = "rage_quit"
        errors = validate(state, self.schema)
        self.assertTrue(any("bias_state: invalid value 'INVALID_STATE'" in e for e in errors))
        self.assertTrue(any("defense_posture: invalid value 'rage_quit'" in e for e in errors))

    def test_relational_vectors_and_reciprocity(self):
        state = json.loads(json.dumps(self.valid_state))
        vec = state["relational_vectors"]["interlocutor_slug"]
        vec["status_dynamic"] = "invalid_dynamic"
        vec["relational_momentum"] = "invalid_momentum"
        vec["perceived_reciprocity"]["perceived_threat"] = 150
        errors = validate(state, self.schema)
        self.assertTrue(any("status_dynamic: invalid value 'invalid_dynamic'" in e for e in errors))
        self.assertTrue(any("relational_momentum: invalid value 'invalid_momentum'" in e for e in errors))
        self.assertTrue(any("150 out of range 0–100" in e for e in errors))

    def test_single_malformed_json_returns_one(self):
        with tempfile.TemporaryDirectory() as tmpdir:
            bad = Path(tmpdir) / "bad.json"
            bad.write_text("{not valid json", encoding="utf-8")
            self.assertEqual(validate_main([str(bad)]), 1)


class TestLinterProseAuditing(unittest.TestCase):
    """Test prose linter pattern matching and leak detection."""

    def audit_text(self, text: str) -> list[dict]:
        with tempfile.NamedTemporaryFile("w", suffix=".md", delete=False, encoding="utf-8") as f:
            f.write(text)
            tmp_path = f.name
        try:
            return audit_file(tmp_path)
        finally:
            if os.path.exists(tmp_path):
                os.remove(tmp_path)

    def test_clean_prose_passes(self):
        clean_text = """---
chapter: 1
movement: 2
---
Julian gripped the edge of the cedar table. The grain was rough under his calloused palm.
He set the ledger down and looked past the open window into the rain.
"We move before sunrise," he said.
"""
        findings = self.audit_text(clean_text)
        self.assertEqual(findings, [])

    def test_detects_system_leaks(self):
        leak_text = """
She entered Realm IV as her cognitive_regime shifted to bypassed_reactive.
Her polyvagal_mode was sympathetic_mobilized and her defense_posture took over.
"""
        findings = self.audit_text(leak_text)
        types = [f["type"] for f in findings]
        matches = [f["match"] for f in findings]
        self.assertTrue(all(t == "System Leak" for t in types))
        self.assertIn("Realm IV", matches)
        self.assertIn("cognitive_regime", matches)
        self.assertIn("bypassed_reactive", matches)
        self.assertIn("polyvagal_mode", matches)
        self.assertIn("defense_posture", matches)

    def test_detects_therapy_labels(self):
        therapy_text = """
He explained that his trauma was an active wound triggering his coping mechanism.
"""
        findings = self.audit_text(therapy_text)
        matches = [f["match"] for f in findings]
        self.assertTrue(any(f["type"] == "System Leak" for f in findings))
        self.assertIn("trauma", matches)
        self.assertIn("active wound", matches)
        self.assertIn("coping mechanism", matches)

    def test_detects_banned_dialogue_and_beats(self):
        banned_text = """
"Are you okay?" she whispered.
Beat.
"I feel like we shouldn't be here," he said gently.
[jaw tightens]
"""
        findings = self.audit_text(banned_text)
        matches = [f["match"].strip() for f in findings]
        self.assertTrue(any("Are you okay?" in m for m in matches))
        self.assertTrue(any("whispered" in m for m in matches))
        self.assertTrue(any("Beat." in m for m in matches))
        self.assertTrue(any("I feel like" in m for m in matches))
        self.assertTrue(any("said gently" in m for m in matches))
        self.assertTrue(any("[jaw tightens]" in m for m in matches))

    def test_linter_loads_rules_from_rules_index_yaml(self):
        rules = _load_rules_index(RULES_INDEX_PATH)
        self.assertIn("system_integrity", rules)
        self.assertIn("dialogue", rules)
        self.assertIn("cleanup_pass", rules)
        self.assertIn("healing journey", rules["system_integrity"]["hard_bans"]["psychological_labels"])
        findings = self.audit_text("She began her healing journey and looked at the door.\n")
        matches = {f["match"].lower() for f in findings}
        self.assertIn("healing journey", matches)
        self.assertIn("looked at", matches)

    def test_broadcast_directory_scans_clean_files_and_only_critical(self):
        with tempfile.TemporaryDirectory() as tmpdir:
            clean_except_broadcast = Path(tmpdir) / "skit.md"
            clean_except_broadcast.write_text('"Of course." He set the cup down.\n', encoding="utf-8")
            proc = subprocess.run(
                [sys.executable, str(ROOT / "Framework" / "linter.py"), tmpdir, "--broadcast", "--only-critical", "--json"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(proc.returncode, 1)
            payload = json.loads(proc.stdout)
            self.assertTrue(payload["has_critical_leaks"])
            self.assertEqual(payload["total_findings"], 1)
            findings = payload["results"][str(clean_except_broadcast.resolve())]
            self.assertEqual(findings[0]["type"], "Broadcast Constraint")


class TestDeploymentDecoupling(unittest.TestCase):
    """Test deploy_framework source files and decoupling."""

    def test_framework_source_files_exist(self):
        missing_files, missing_dirs = deploy_framework.validate_source_files(deploy_framework.get_source_dir())
        self.assertEqual(missing_files, [])
        self.assertEqual(missing_dirs, [])

    def test_simulator_and_images_not_in_framework_dirs(self):
        self.assertNotIn("Simulator", deploy_framework.FRAMEWORK_DIRS)
        self.assertNotIn("Images", deploy_framework.FRAMEWORK_DIRS)

    def test_blocked_target_detects_framework(self):
        self.assertTrue(deploy_framework.is_blocked_target("/some/path/Simulacra"))
        self.assertTrue(deploy_framework.is_blocked_target("/some/path/Authors_Framework"))

    def test_in_place_update_preserves_host_files_and_is_repeatable(self):
        with tempfile.TemporaryDirectory() as directory:
            target = Path(directory) / "Simulacra"
            pipeline = target / "Framework/CognitivePipeline.md"
            pipeline.parent.mkdir(parents=True)
            pipeline.write_text("Previous release")
            muse_skill = target / "Muse.AI/SKILL.md"
            muse_skill.parent.mkdir()
            muse_skill.write_text("Previous host procedure")
            shared_skill = target / "SKILL.md"
            shared_skill.write_text("Previous shared procedure")
            private = ["Characters/_template.yaml", "Characters/guest_log.yaml",
                       "Simulator/guest.sqlite3", "scripts/host.py", "HOST.md"]
            for name in private:
                path = target / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(b"host-owned")
            cmd = [sys.executable, str(ROOT / "scripts/run.py"), "deploy", "--update", str(target)]
            preview = subprocess.check_output([*cmd, "--check"], text=True)
            self.assertIn("Framework/CognitivePipeline.md", preview)
            self.assertEqual(pipeline.read_text(), "Previous release")
            subprocess.run(cmd, check=True, capture_output=True)
            self.assertEqual(pipeline.read_bytes(), (ROOT / "Framework/CognitivePipeline.md").read_bytes())
            self.assertEqual(muse_skill.read_bytes(), (ROOT / "Muse.AI/SKILL.md").read_bytes())
            self.assertEqual(shared_skill.read_bytes(), (ROOT / "SKILL.md").read_bytes())
            guide = Path("Framework/Mechanics/erotica.md")
            self.assertEqual((target / guide).read_bytes(), (ROOT / guide).read_bytes())
            self.assertIn("Updated 0 files", subprocess.check_output(cmd, text=True))
            help_text = subprocess.check_output(
                [sys.executable, "scripts/run.py", "golem", "loop", "--db", "test.db", "prepare", "--help"],
                cwd=target, text=True,
            )
            self.assertIn("--executive", help_text)
            for name in private:
                self.assertEqual((target / name).read_bytes(), b"host-owned")

    def test_update_migrates_somatic_defaults_in_installed_and_private_cards(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            target = root / "installed"
            pipeline = target / "Framework/CognitivePipeline.md"
            pipeline.parent.mkdir(parents=True)
            pipeline.write_text("old release")
            installed = target / "Characters/guest.yaml"
            installed.parent.mkdir()
            installed.write_text("name: Guest # retained\n")
            profiles = root / "profiles"
            private = profiles / "rowan/character.yaml"
            private.parent.mkdir(parents=True)
            private.write_text("name: Rowan\nbiological_sex: female\narousal_regions: []\n")
            grouped = installed.with_name("ensemble.yaml")
            grouped.write_text("characters:\n  a: {name: A, somatic_baselines: {estradiol: 28}}\n"
                               "  b: {name: B, arousal_regions: [clitoris]}\n")
            log = private.with_name("character_log.yaml")
            log.write_text("character_id: rowan\n")
            cards = (installed, private, grouped)
            originals = {p: p.read_bytes() for p in cards}
            cmd = [sys.executable, str(ROOT / "scripts/run.py"), "deploy", "--update", str(target),
                   "--characters-dir", str(profiles)]
            preview = subprocess.check_output([*cmd, "--check"], text=True)
            self.assertIn("4 character-card entries", preview)
            self.assertEqual(originals, {p: p.read_bytes() for p in cards})
            self.assertFalse(list(root.rglob("*.bak")))
            subprocess.run(cmd, check=True, capture_output=True)
            guest = yaml.safe_load(installed.read_text())
            self.assertEqual(guest["physiology_calibration"]["orgasm_threshold"], 85)
            self.assertEqual(guest["physiology_calibration"]["orgasm_recovery_minutes"], 10)
            for key in ("pleasure_sources", "physical_pleasure_sources", "sexual_pleasure_sources"):
                self.assertEqual(guest[key], [])
            self.assertEqual((guest["biological_sex"], guest["somatic_baselines"], guest["arousal_regions"]),
                             ("unspecified", {}, None))
            rowan = yaml.safe_load(private.read_text())
            self.assertEqual((rowan["biological_sex"], rowan["arousal_regions"]), ("female", []))
            group = yaml.safe_load(grouped.read_text())["characters"]
            self.assertEqual(group["a"]["somatic_baselines"], {"estradiol": 28})
            self.assertIsNone(group["a"]["arousal_regions"])
            self.assertEqual(group["b"]["arousal_regions"], ["clitoris"])
            self.assertIn("# retained", installed.read_text())
            self.assertEqual(log.read_text(), "character_id: rowan\n")
            migrated = {p: p.read_bytes() for p in cards}
            self.assertIn("0 character-card entries", subprocess.check_output([*cmd, "--check"], text=True))
            subprocess.run(cmd, check=True, capture_output=True)
            self.assertEqual(migrated, {p: p.read_bytes() for p in cards})
            for path in cards:
                backup, = path.parent.glob(path.name + ".predeploy-*.bak")
                self.assertEqual(backup.read_bytes(), originals[path])

    def test_update_preflights_all_files_before_replacement(self):
        with tempfile.TemporaryDirectory() as directory:
            target = Path(directory)
            pipeline = target / "Framework/CognitivePipeline.md"
            pipeline.parent.mkdir()
            pipeline.write_text("Previous release")
            (target / "scripts/golem.py").mkdir(parents=True)
            with self.assertRaisesRegex(ValueError, "golem.py"):
                deploy_framework.update_installation(ROOT, target)
            self.assertEqual(pipeline.read_text(), "Previous release")

    def test_in_place_update_rolls_back_runtime_and_cards_together(self):
        with tempfile.TemporaryDirectory() as directory:
            target = Path(directory)
            pipeline = target / "Framework/CognitivePipeline.md"
            pipeline.parent.mkdir()
            pipeline.write_text("Previous release")
            card = target / "Characters/a.yaml"
            card.parent.mkdir()
            card.write_text("name: A\n")
            replace = os.replace

            def fail_replacement(src, dst):
                if dst == pipeline and Path(src).parent.parent.name == "new":
                    raise OSError("injected runtime replacement failure")
                return replace(src, dst)

            with patch.object(deploy_framework.os, "replace", side_effect=fail_replacement):
                with self.assertRaisesRegex(OSError, "injected runtime replacement failure"):
                    deploy_framework.update_installation(ROOT, target)
            self.assertEqual(card.read_text(), "name: A\n")
            self.assertEqual(pipeline.read_text(), "Previous release")

            card.with_name("z.yaml").write_text("name: Z\nphysiology_calibration: {unsupported_rate: 1}\n")
            with self.assertRaisesRegex(ValueError, "physiology_calibration"):
                deploy_framework.update_installation(ROOT, target)
            self.assertEqual(card.read_text(), "name: A\n")
            self.assertEqual(pipeline.read_text(), "Previous release")
            self.assertFalse((target / "SKILL.md").exists())


if __name__ == "__main__":
    unittest.main()
