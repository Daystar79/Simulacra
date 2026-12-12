import json
import sqlite3
import unittest

from scripts.golem_loop_modules import learning, recall


class TestWeightedRecall(unittest.TestCase):
    def test_two_week_boundary_intensity_and_notebook(self):
        with sqlite3.connect(":memory:") as db:
            db.row_factory = sqlite3.Row
            db.execute("CREATE TABLE memories(id,kind,summary,cues,created_at)")
            db.execute("INSERT INTO memories VALUES ('legacy','dream','A ferry. More detail.',?,?)",
                       (json.dumps(["ferry"]), "2026-01-01T00:00:00+00:00"))
            recall.ensure_schema(db)
            for ident, intensity, ts in (("strong", 90, 1700000000), ("recent", 50, 1768000000)):
                recall.index_entry(db, {"id": ident, "kind": "detailed", "summary": "Kept in full. Detail.",
                                        "cues": ["ferry"], "emotional_intensity": intensity}, "stored", ts)
            def lookup(at):
                return recall.ranked(db, "the ferry", set(), at + "+00:00", 8)
            self.assertNotIn("detail", lookup("2026-01-14T23:59:59")[-1])
            results = lookup("2026-01-15T00:00:00")
            self.assertEqual([r["id"] for r in results], ["strong", "recent", "legacy"])
            self.assertEqual(results[-1]["summary"], "A ferry.")
            self.assertEqual(results[-1]["kind"], "dream")
            self.assertNotIn("detail", results[0])
            recall.use_notebook(db, {"write": "Ferry ticket #429."}, "event", results[-1]["at"])
            page = recall.use_notebook(db, {"read": "TICKET"}, "later", results[0]["at"])
            self.assertEqual(page["entries"][0]["note"], "Ferry ticket #429.")
            self.assertEqual(recall.ranked(db, "ticket", set(), None, 8), [])

    def test_fuzzy_cue_and_summary_search_reach_redescribed_memory(self):
        with sqlite3.connect(":memory:") as db:
            db.row_factory = sqlite3.Row
            db.execute("CREATE TABLE memories(id,kind,summary,cues,created_at)")
            recall.ensure_schema(db)
            recall.index_entry(db, {"id": "cover", "kind": "detailed", "emotional_intensity": 50,
                                    "summary": "Rob made Talia a book-cover portrait of her as Margarita.",
                                    "cues": ["master and margarita cover", "witch on the moon"]}, "stored", 1700000000)
            recall.index_entry(db, {"id": "quilt", "kind": "detailed", "emotional_intensity": 50,
                                    "summary": "She kept the cedar quilt with the stitched river pattern.",
                                    "cues": ["winter storage"]}, "stored", 1700000000)
            # Same scene, fresh words: no cue phrase occurs verbatim, but the
            # cue content words do — fuzzy cue matching must reach the memory.
            hits = recall.ranked(db, "a book cover for the master and, across the moon, margarita herself",
                                 set(), "2026-01-01T00:00:00+00:00", 8)
            self.assertIn("cover", [m["id"] for m in hits])
            # No cue matches at all: the summary text itself is searched.
            hits = recall.ranked(db, "the cedar quilt and its stitched river",
                                 set(), "2026-01-01T00:00:00+00:00", 8)
            self.assertIn("quilt", [m["id"] for m in hits])
            # A single shared word is not a search.
            self.assertEqual(recall.ranked(db, "river", set(), "2026-01-01T00:00:00+00:00", 8), [])

    def test_episodic_recall_searches_beyond_recency_scan_and_ranks_relevance_first(self):
        with sqlite3.connect(":memory:") as db:
            db.row_factory = sqlite3.Row
            db.execute("""CREATE TABLE events (id TEXT PRIMARY KEY, due REAL NOT NULL,
                          input TEXT NOT NULL, status TEXT NOT NULL DEFAULT 'queued',
                          request TEXT, decision TEXT)""")

            def add(ident, due, text, reply, intensity):
                db.execute("INSERT INTO events VALUES (?,?,?,?,?,?)", (
                    ident, due,
                    json.dumps({"id": ident, "kind": "incoming", "text": text,
                                "relationship_target": "rob"}),
                    "resolved",
                    json.dumps({"emotional_intensity": intensity}),
                    json.dumps({"reply": reply})))

            # The on-topic old episode: modest intensity, many shared tokens.
            add("old-cover", 1000.0, "the master and margarita cover with behemoth the cat",
                "I loved the margarita cover and the witch on the moon.", 40)
            # 600 newer filler events push it beyond a 500-event recency scan.
            for i in range(600):
                add(f"filler-{i}", 2000.0 + i, f"filler note number {i} about lunch",
                    "Okay.", 10)
            # A recent strength-100 episode sharing only the minimum tokens.
            add("loud-recent", 9000.0, "cover moon tonight was intense",
                "What a night.", 100)
            query = {"kind": "incoming",
                     "text": "the master and margarita cover, behemoth under the moon"}
            hits = learning.recall_past_episodes(db, query, 10000.0, target="rob", limit=4)
            self.assertTrue(hits, "episodic recall returned nothing")
            self.assertEqual(hits[0]["id"], "episode:old-cover")

    def test_physical_sensation_and_intent_can_each_sustain_recall(self):
        with sqlite3.connect(":memory:") as db:
            db.row_factory = sqlite3.Row
            db.execute("CREATE TABLE memories(id,kind,summary,cues,created_at)")
            recall.ensure_schema(db)
            body = {"somatic_map": {"left_hand": {"cold": 92}}}
            for ident, signals in (("cold", {"physical_intensity": recall.physical_intensity(body)}),
                                   ("promise", {"remember_by_choice": True}), ("routine", {})):
                entry = {"id": ident, "kind": "detailed", "emotional_intensity": 12,
                         "cues": ["door"], "summary": "At the door. A second detail.", **signals}
                recall.index_entry(db, entry, "stored", 1700000000)
            results = recall.ranked(db, "door", set(), "2026-01-01T00:00:00+00:00", 8)
            self.assertEqual([m["strength"] for m in results], [92, 85, 12])
            self.assertEqual([m.get("detail") for m in results], [None, None, "key_point"])
            self.assertTrue(all(m["emotional_intensity"] == 12 for m in results))
