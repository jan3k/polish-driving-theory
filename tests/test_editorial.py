import hashlib
from pathlib import Path
import sqlite3
import tempfile
import unittest
from unittest.mock import patch

import editorial


class EditorialTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        base = Path(self.temp.name)
        path_patch = patch.object(editorial, "DATA", base)
        path_patch.start()
        self.addCleanup(path_patch.stop)
        (base / "sources").mkdir()
        (base / "sources/PoRD.pdf").write_bytes(b"fixture")
        (base / "sources/PoRD.txt").write_text("Art. 19. 1. Kierujący pojazdem...")
        self.db = sqlite3.connect(":memory:")
        self.addCleanup(self.db.close)
        self.db.executescript("""
            CREATE TABLE questions(id INTEGER PRIMARY KEY, rev TEXT, answer TEXT, options TEXT, media TEXT,active INT,text TEXT,topic TEXT);
            CREATE TABLE assets(name TEXT PRIMARY KEY,sha256 TEXT,status TEXT);
            INSERT INTO questions VALUES(8,'v1','N','{"T":"Tak","N":"Nie"}','film.wmv',1,'Czy ...?','');
            INSERT INTO assets VALUES('film.wmv','oryginalny','ready');
        """)
        editorial.init(self.db)
        self.record = {
            "id": 8,
            "rev": "v1",
            "answer": "N",
            "summary": "Opis wyniku.",
            "options": {"T": "Powód odrzucenia.", "N": "Powód wyboru."},
            "unit": "art. 19 ust. 1",
            "source": "PoRD",
            "url": editorial.SOURCE,
            "reviewer": "redakcja",
            "reviewer_type": "ai",
            "verified_on": "2026-12-06",
            "source_as_of": "2026-12-06",
            "source_sha256": hashlib.sha256(b"fixture").hexdigest(),
            "media_sha256": "oryginalny",
            "media_evidence": "Szczegół materiału wideo.",
            "status": "source_checked",
        }

    def test_bad_evidence_does_not_count(self):
        for mutation in (
            {"source_sha256": "0" * 64},
            {"url": "https://example.invalid"},
            {"unit": "art. 812"},
            {"unit": "art. 19 ust. 999 pkt 999"},
            {"unit": "art. 19 ust. 1 pkt 999"},
            {"media_evidence": True},
            {"media_sha256": "inne"},
            {"options": {"N": "Tak jest."}},
            {"options": {"T": "tak", "N": "nie"}},
            {"answer": "T"},
            {"status": "human_reviewed"},
        ):
            with self.subTest(mutation=mutation), self.assertRaises(ValueError):
                editorial.save(self.db, dict(self.record, **mutation))
        self.assertFalse(editorial.coverage(self.db)["content_complete"])

    def test_amendment_citation_ignores_nested_quoted_paragraph(self):
        from redakcja.jednostki import validate

        text = "§ 1. Zmiany:\n1) wprowadza się zapis:\n„§ 11. Pierwszy.\n§ 12. Drugi.”;\n2) następna zmiana.\n§ 2. Ogłasza się."
        validate(text, "§ 1 pkt 2")
        with self.assertRaises(ValueError):
            validate(text, "§ 1 pkt 3")

    def test_source_server_returning_an_access_page_preserves_review(self):
        import json
        import source_check

        editorial.save(self.db, self.record)
        path = editorial.DATA / "law-check.json"
        path.write_text(json.dumps({"last_success": "wcześniejsza udana kontrola"}))

        def unavailable(url):
            return (
                b"<html>Verify you are human</html>"
                if url.endswith("pdf")
                else b'{"references":{}, "inForce":"yes"}'
            )

        with patch.object(source_check, "get_bytes", side_effect=unavailable):
            report = source_check.check_law_sources(self.db)
        self.assertEqual(report["last_success"], "wcześniejsza udana kontrola")
        self.assertTrue(any("error" in event for event in report["sources"]))
        self.assertEqual(
            editorial.explanation(self.db, 8, "v1")["status"], "source_checked"
        )

    def test_restore_and_revise(self):
        for item in (
            self.record,
            dict(self.record, summary="Samodzielna korekta."),
            self.record,
            self.record,
        ):
            editorial.save(self.db, item)
        self.assertEqual(
            self.db.execute("SELECT COUNT(*) FROM editorial_history").fetchone()[0], 3
        )
        self.assertTrue(editorial.coverage(self.db)["content_complete"])
        self.db.execute("UPDATE questions SET rev='v2'")
        self.assertEqual(editorial.explanation(self.db, 8, "v2")["status"], "stale")
        self.assertFalse(editorial.coverage(self.db)["content_complete"])
        self.assertEqual(
            editorial.explanation(self.db, 8, "v1")["status"], "source_checked"
        )

    def test_seed_correction_preserves_newer_owner_edit(self):
        editorial.resume_record(self.db, self.record)
        corrected = dict(self.record, summary="Poprawiona treść pakietu.")
        editorial.resume_record(self.db, corrected)
        self.assertEqual(editorial.explanation(self.db, 8, "v1"), corrected)
        manual = dict(corrected, summary="Korekta właściciela.")
        editorial.save(self.db, manual)
        editorial.resume_record(self.db, self.record)
        self.assertEqual(editorial.explanation(self.db, 8, "v1"), manual)

    def test_topics_survive_resume(self):
        editorial.classify(self.db)
        editorial.set_topic(self.db, 8, "v1", "Manewry", "korekta")
        editorial.classify(self.db)
        self.assertEqual(
            self.db.execute("SELECT topic FROM questions").fetchone()[0], "Manewry"
        )

