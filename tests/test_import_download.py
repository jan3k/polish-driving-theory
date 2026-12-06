import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from importer.download import load


class Payload:
    def __init__(self, body, content_range, status=206):
        from io import BytesIO

        self.stream = BytesIO(body)
        self.headers = {"Content-Range": content_range}
        self.status = status

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.stream.close()

    def read(self, size):
        return self.stream.read(size)


class RangeDownloadTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.path = Path(temporary.name) / "sources.zip"
        self.meta = {
            "url": "https://www.gov.pl/source.zip",
            "bytes": 8,
            "etag": '"v2"',
            "modified": "Sun, 06 Dec 2026 10:00:00 GMT",
            "filename": "source.zip",
        }
        self.patch = patch("importer.download.metadata", return_value=self.meta)
        self.patch.start()
        self.addCleanup(self.patch.stop)

    def test_interrupted_replacement_never_returns_same_size_old_archive(self):
        self.path.write_bytes(b"olddata!")
        Path(str(self.path) + ".part").write_bytes(bytes(8))
        Path(str(self.path) + ".download.json").write_text(
            json.dumps({"meta": self.meta, "start": 0, "done": [], "complete": False})
        )
        with patch(
            "importer.download.urllib.request.urlopen",
            return_value=Payload(b"newdata!", "bytes 0-7/8"),
        ) as request:
            load(self.meta["url"], self.path)
            self.assertEqual(request.call_args[0][0].get_header("Range"), "bytes=0-7")
        self.assertEqual(self.path.read_bytes(), b"newdata!")
        with patch(
            "importer.download.urllib.request.urlopen",
            side_effect=AssertionError("unexpected GET"),
        ):
            load(self.meta["url"], self.path)

    def test_invalid_content_range_does_not_replace_previous_archive(self):
        self.path.write_bytes(b"olddata!")
        with (
            patch(
                "importer.download.urllib.request.urlopen",
                side_effect=lambda *a, **k: Payload(b"newdata!", "bytes 1-8/9"),
            ),
            patch("importer.download.time.sleep"),
            self.assertRaisesRegex(ValueError, "zakresu"),
        ):
            load(self.meta["url"], self.path)
        self.assertEqual(self.path.read_bytes(), b"olddata!")

    def test_forced_repair_refetches_complete_cached_entity(self):
        self.path.write_bytes(b"badbytes")
        Path(str(self.path) + ".download.json").write_text(
            json.dumps({"meta": self.meta, "start": 0, "done": [0], "complete": True})
        )
        with patch(
            "importer.download.urllib.request.urlopen",
            return_value=Payload(b"newdata!", "bytes 0-7/8"),
        ):
            load(self.meta["url"], self.path, force=True)
        self.assertEqual(self.path.read_bytes(), b"newdata!")


if __name__ == "__main__":
    unittest.main()
