import json
import sqlite3
import unittest
import zlib
from datetime import datetime, timezone

from scripts.golem_loop_modules import learning, recall


class TestWeightedRecall(unittest.TestCase):
    def test_reintroduced_topic_recalls_a_gist_beyond_the_old_scan_limit(self):
        with sqlite3.connect(":memory:") as db:
            db.row_factory = sqlite3.Row
            db.execute("CREATE TABLE events (id TEXT PRIMARY KEY, due REAL, input TEXT, decision TEXT, status TEXT, request TEXT)")
            original = {"id": "cover", "kind": "incoming", "text": "Bulgakov's Margarita cover shows Behemoth."}
            reply = {"reply": "I picked the version with Margarita and Behemoth. The back is blank."}
            db.execute("INSERT INTO events VALUES (?, ?, ?, ?, 'resolved', ?)",
                       ("cover", 1000, json.dumps(original), json.dumps(reply), '{"emotional_intensity":40}'))
            db.executemany("INSERT INTO events VALUES (?, ?, ?, '{}', 'resolved', ?)", (
                (f"other-{i}", 2000 + i, json.dumps({
                    "id": f"other-{i}", "kind": "world", "context": "Bulgakov cover design for an unrelated volume.",
                }), '{"emotional_intensity":100}')
                for i in range(823)
            ))
            recalled, = learning.recall_past_episodes(
                db, {"text": "On those covers, is Behemoth beside Margarita in the Bulgakov artwork?"},
                9000, limit=1, scan_limit=1,
            )
            self.assertEqual(recalled["id"], "episode:cover")
            self.assertEqual(recalled["detail"], "key_point")
            self.assertIn("Behemoth", recalled["summary"])
            self.assertNotIn("back is blank", recalled["summary"])
            self.assertEqual(json.loads(db.execute("SELECT decision FROM events WHERE id='cover'").fetchone()[0]), reply)

    def test_stored_cues_and_summaries_match_in_different_words(self):
        with sqlite3.connect(":memory:") as db:
            db.row_factory = sqlite3.Row
            db.execute("CREATE TABLE memories(id,kind,summary,cues,created_at)")
            recall.ensure_schema(db)
            for entry in (
                {"id": "cover", "summary": "Chose the cover with Margarita and Behemoth. A second detail.",
                 "cues": ["margarita portrait", "behemoth cat"], "emotional_intensity": 30},
                {"id": "face", "summary": "Saw an unrelated picture.", "cues": ["her face"], "emotional_intensity": 100},
            ):
                recall.index_entry(db, {**entry, "kind": "detailed"}, "stored", 1700000000)
            memories = recall.ranked(db, "Behemoth is beside her face as Margarita on the cover", set(), None, 2)
            self.assertEqual([memory["id"] for memory in memories], ["cover", "face"])
            self.assertEqual(memories[0]["summary"], "Chose the cover with Margarita and Behemoth.")
            self.assertEqual(memories[0]["detail"], "key_point")

    def test_stored_term_index_backfills_and_tracks_authored_edits(self):
        with sqlite3.connect(":memory:") as db:
            db.row_factory = sqlite3.Row
            db.execute("CREATE TABLE memories(id,kind,summary,cues,created_at)")
            recall.ensure_schema(db)
            original = {"id": "card", "summary": "Bulgakov picked a cover with Behemoth.", "cues": ["book choice"]}
            recall.sync_authored(db, {"detailed": [original]}, "original")
            db.execute("DROP TABLE memory_terms")
            recall.ensure_schema(db)
            before, = recall.ranked(db, "On the covers Behemoth appears", set(), None, 4)
            self.assertEqual(before["id"], "card")
            self.assertEqual(recall.ranked(db, "", {"book choice"}, None, 4)[0]["id"], "card")
            revised = {"id": "card", "summary": "A new photo of the north pier.", "cues": ["harbor weather"]}
            recall.sync_authored(db, {"detailed": [revised]}, "revised")
            self.assertEqual(recall.ranked(db, "On the covers Behemoth appears", set(), None, 4), [])
            self.assertEqual(recall.ranked(db, "The north pier", set(), None, 4)[0]["summary"], revised["summary"])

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

    def test_recent_episodes_break_relevance_ties_and_include_resolved_outcome(self):
        with sqlite3.connect(":memory:") as db:
            db.row_factory = sqlite3.Row
            db.execute("CREATE TABLE events (id TEXT PRIMARY KEY, due REAL, input TEXT, decision TEXT, status TEXT, request TEXT)")
            boundary = 1700000000
            for ident, due, words, intensity in (
                ("distinct", boundary - 86400, "Bicycle brake inspection.", 30),
                ("old", boundary, "Bicycle brake.", 100),
                ("recent", boundary + 1, "Bicycle brake.", 40),
            ):
                db.execute("INSERT INTO events VALUES (?, ?, ?, ?, 'resolved', ?)", (
                    ident, due, json.dumps({"kind": "incoming", "text": words}),
                    json.dumps({"outcome": "A seized bolt delayed the repair. A later detail."}),
                    json.dumps({"emotional_intensity": intensity}),
                ))
            hits = learning.recall_past_episodes(
                db, {"text": "bicycle brake inspection"}, boundary + 86400,
                recent_after=boundary, scan_limit=3,
            )
            self.assertEqual([hit["id"] for hit in hits], ["episode:distinct", "episode:recent", "episode:old"])
            self.assertEqual(hits[1]["summary"], "Bicycle brake. A seized bolt delayed the repair.")
            self.assertEqual(hits[2]["summary"], "Bicycle brake.")

    def test_compress_old_memories_gists_only_old_weak_and_archives_full_text(self):
        with sqlite3.connect(":memory:") as db:
            db.row_factory = sqlite3.Row
            db.execute("CREATE TABLE memories(id,kind,summary,cues,created_at)")
            recall.ensure_schema(db)
            now = 1800000000
            old = now - 20 * 86400
            full = "A long summary about the ferry ticket nobody needs in full. Second sentence with detail."
            recall.index_entry(db, {"id": "old-weak", "kind": "detailed", "emotional_intensity": 40,
                                    "summary": full, "cues": ["ferry"]}, "stored", old)
            recall.index_entry(db, {"id": "old-strong", "kind": "detailed", "emotional_intensity": 90,
                                    "summary": full, "cues": ["ferry"]}, "stored", old)
            recall.index_entry(db, {"id": "recent", "kind": "detailed", "emotional_intensity": 40,
                                    "summary": full, "cues": ["ferry"]}, "stored", now - 3600)
            at = datetime.fromtimestamp(now, timezone.utc).isoformat()
            result = recall.compress_old_memories(db, at=at)
            self.assertEqual(result["candidates"], 2)
            self.assertEqual(result["compressed"], 1)
            self.assertGreater(result["bytes_saved"], 0)
            # Old weak memory is now the gist, full text archived losslessly.
            row = db.execute("SELECT summary, point FROM recall_cards WHERE id='old-weak'").fetchone()
            self.assertEqual(row["summary"], "A long summary about the ferry ticket nobody needs in full.")
            self.assertEqual(row["point"], row["summary"])
            blob = db.execute("SELECT compressed FROM memory_archive WHERE memory_id='old-weak'").fetchone()
            self.assertEqual(zlib.decompress(blob["compressed"]).decode("utf-8"), full)
            # Strong and recent memories keep their full text.
            for ident in ("old-strong", "recent"):
                self.assertEqual(db.execute("SELECT summary FROM recall_cards WHERE id=?", (ident,)).fetchone()[0], full)
            # Recall still finds the compressed memory and serves the same gist.
            hits = recall.ranked(db, "ferry", set(), at, 8)
            self.assertIn("old-weak", [h["id"] for h in hits])
            hit = next(h for h in hits if h["id"] == "old-weak")
            self.assertEqual(hit["summary"], "A long summary about the ferry ticket nobody needs in full.")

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
