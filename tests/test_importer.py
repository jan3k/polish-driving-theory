import json
import sqlite3
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

from importer.catalog import import_catalog, members
from importer.sources import check


def row(i=1, text="Ta sama treść?", cat="A,B", key="T", scope="PODSTAWOWY", media=""):
    return {
        "Lp": 1,
        "Numer pytania": str(i),
        "Pytanie": text,
        "Kategorie": cat,
        "Media": media,
        "Odpowiedź A": "Jeden" if key in "ABC" else "",
        "Odpowiedź B": "Dwa" if key in "ABC" else "",
        "Odpowiedź C": "Trzy" if key in "ABC" else "",
        "Poprawna odp": key,
        "Zakres struktury": scope,
        "Liczba punktów": "3",
    }


class ImportTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.file = self.root / "source.xlsx"
        self.file.write_bytes(b"v1")
        self.rows = {
            "katalog": [row(1), row(2), row(3, cat="B1,B+E"), row(4, key="B")],
            "W trakcie weryfikacji": [row(5)],
        }
        self.mock = patch(
            "importer.catalog.workbook", side_effect=lambda path: self.rows
        )
        self.mock.start()
        self.addCleanup(self.mock.stop)

    def imp(self, **kwargs):
        return import_catalog(self.root, self.file, **kwargs)

    def records(self, sql):
        db = sqlite3.connect(self.root / "prawko.sqlite")
        try:
            return db.execute(sql).fetchall()
        finally:
            db.close()

    def test_exact_category_empty_rows_under_review_and_equal_text(self):
        self.rows["katalog"].append({"Lp": 15, "Numer pytania": None, "Pytanie": None})
        report = self.imp()
        self.assertEqual(
            self.records("select id from questions order by id"), [(1,), (2,), (4,)]
        )
        self.assertEqual(report["sheets"]["katalog_empty"], 1)
        self.assertEqual(report["scope_issues"], [4])
        self.assertEqual(
            self.records("select answer from questions where id=4"), [("B",)]
        )
        self.assertEqual(
            self.records(
                "select id from source_rows where sheet='W trakcie weryfikacji'"
            ),
            [(5,)],
        )

    def test_idempotence_and_revisions(self):
        self.imp()
        self.imp()
        self.assertEqual(self.records("select count(*) from revisions"), [(3,)])
        self.assertEqual(self.records("select count(*) from source_releases"), [(1,)])
        old = self.records("select rev from questions where id=1")[0][0]
        self.file.write_bytes(b"v2")
        self.rows["katalog"][0] = row(1, key="N")
        report = self.imp()
        self.assertEqual(report["diff"]["changed"], [1])
        new = self.records("select rev from questions where id=1")[0][0]
        self.assertNotEqual(old, new)
        self.assertEqual(
            self.records("select count(*) from revisions where id=1"), [(2,)]
        )
        snapshot = json.loads(
            self.records(
                "select record from revisions where id=1 and rev='" + old + "'"
            )[0][0]
        )
        self.assertEqual(snapshot["answer"], "T")

    def test_removal_and_restoration(self):
        self.imp()
        self.rows["katalog"].pop(1)
        self.file.write_bytes(b"v2")
        self.assertEqual(self.imp()["diff"]["removed"], [2])
        self.rows["katalog"].append(row(2))
        self.file.write_bytes(b"v3")
        self.assertEqual(self.imp()["diff"]["restored"], [2])

    def test_failed_release_rolls_back(self):
        self.imp()
        old = self.records("select * from catalog_state")
        self.rows["katalog"][0] = row(1, media="missing.jpg")
        self.file.write_bytes(b"v2")
        with self.assertRaisesRegex(ValueError, "multimediów"):
            self.imp(require_ready=True)
        self.assertEqual(self.records("select * from catalog_state"), old)
        self.assertEqual(
            self.records("select count(*) from revisions where id=1"), [(1,)]
        )
        self.rows["katalog"][0] = row(1, key="?")
        with self.assertRaises(ValueError):
            self.imp()
        self.assertEqual(self.records("select * from catalog_state"), old)

    def test_media_changes_revision_same_filename(self):
        path = self.root / "pack.zip"
        self.rows["katalog"][0] = row(1, media="test.jpg")
        for payload in (b"old", b"new"):
            with zipfile.ZipFile(path, "w") as archive:
                archive.writestr("folder/test.jpg", payload)
            report = self.imp(zips=[path], require_ready=False)
        self.assertEqual(report["diff"]["changed"], [1])
        self.assertEqual(
            self.records("select count(*) from revisions where id=1"), [(2,)]
        )
        with zipfile.ZipFile(path, "a") as archive:
            archive.writestr("another/test.jpg", b"different")
        with self.assertRaisesRegex(ValueError, "Kolizja"):
            members([path])

    def test_partial_archive_cannot_replace_active_catalog(self):
        full = self.root / "full.zip"
        part = self.root / "part.zip"
        self.rows["katalog"][0] = row(1, media="one.jpg")
        self.rows["katalog"][1] = row(2, media="two.jpg")
        with zipfile.ZipFile(full, "w") as archive:
            archive.writestr("folder/one.jpg", b"one")
            archive.writestr("folder/two.jpg", b"two")
        with zipfile.ZipFile(part, "w") as archive:
            archive.writestr("other/two.jpg", b"two")
        self.imp(zips=[full], require_ready=False)
        old = self.records("select * from catalog_state")
        with self.assertRaisesRegex(ValueError, "Niekompletny manifest"):
            self.imp(zips=[part])
        self.assertEqual(self.records("select * from catalog_state"), old)

    def test_corrupted_ready_mp4_is_rebuilt_from_real_archive(self):
        from shutil import which

        from importer.media import prepare_media

        path = Path("data/cache/mi2.zip")
        if not path.exists() or not which("ffmpeg"):
            self.skipTest("Brak lokalnego archiwum MI lub FFmpeg")
        self.rows["katalog"] = [row(1, media="1A1201.wmv")]
        self.imp(zips=[path], require_ready=False)
        self.assertFalse(prepare_media(self.root, [path], workers=1))
        mp4 = self.root / self.records("SELECT path FROM assets")[0][0]
        size = mp4.stat().st_size
        self.assertGreater(size, 1)
        mp4.write_bytes(b"")
        self.assertFalse(prepare_media(self.root, [path], workers=1))
        self.assertGreater(mp4.stat().st_size, 1)
        self.assertEqual(
            self.records("SELECT status,bytes FROM assets"),
            [("ready", mp4.stat().st_size)],
        )

    def test_failed_staged_media_update_preserves_publication(self):
        from shutil import which

        from importer.__main__ import stage_release

        source = Path("data/cache/mi2.zip")
        if not source.exists() or not which("ffmpeg"):
            self.skipTest("Brak lokalnego zdjęcia MI lub FFmpeg")
        archive_path = self.root / "tiny.zip"
        with zipfile.ZipFile(source) as source_file:
            photo = source_file.read("cz. 2/1A5306.jpg")
        self.rows["katalog"] = [row(1, media="1A5306.jpg")]
        with zipfile.ZipFile(archive_path, "w") as archive:
            archive.writestr("folder/1A5306.jpg", photo)
        stage_release(
            self.root, self.file, [archive_path], {"local": "catalog.xlsx"}, 1
        )
        stage_release(
            self.root, self.file, [archive_path], {"local": "catalog.xlsx"}, 1
        )
        self.assertEqual(
            self.records("SELECT catalog_sha FROM source_material_history"),
            self.records("SELECT catalog_sha FROM source_releases"),
        )
        before = self.records("SELECT * FROM catalog_state")
        rev = self.records("SELECT rev FROM questions")
        self.assertEqual(self.records("SELECT status FROM assets"), [("ready",)])
        self.assertEqual(
            self.records("SELECT count(*) FROM source_material_history"), [(1,)]
        )
        with zipfile.ZipFile(archive_path, "w") as archive:
            archive.writestr("folder/1A5306.jpg", b"not an image")
        with self.assertRaisesRegex(ValueError, "dekodowania"):
            stage_release(
                self.root, self.file, [archive_path], {"local": "catalog.xlsx"}, 1
            )
        self.assertEqual(self.records("SELECT * FROM catalog_state"), before)
        self.assertEqual(self.records("SELECT rev FROM questions"), rev)
        self.assertEqual(self.records("SELECT status FROM assets"), [("ready",)])

    def test_failed_source_check_keeps_last_success(self):
        path = self.root / "source-check.json"
        path.write_text(json.dumps({"checked_at": "2026-01-03T00:00:00+00:00"}))
        with (
            patch("importer.sources.discover", side_effect=OSError("offline")),
            self.assertRaises(OSError),
        ):
            check(self.root)
        state = json.loads(path.read_text())
        self.assertEqual(state["checked_at"], "2026-01-03T00:00:00+00:00")
        self.assertEqual(state["error"], "offline")

    def test_real_catalog(self):
        fixture = Path("data/cache/072026.xlsx")
        if not fixture.exists():
            self.skipTest("Brak lokalnego XLSX 07/2026")
        self.mock.stop()
        result = import_catalog(self.root, fixture, require_ready=False)
        self.assertEqual(result["active"], 2135)
        self.assertEqual(result["scope_issues"], [3759, 3761, 4600, 7462, 13560, 13684])
        self.assertEqual(result["sheets"]["W trakcie weryfikacji_B"], 164)


if __name__ == "__main__":
    unittest.main()
