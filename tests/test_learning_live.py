"""Przepływy HTTP na kopii lokalnego wydania MI. Brak zapisu do postępu właściciela."""
import contextlib
from http.client import HTTPConnection
import json
from pathlib import Path
import shutil
import sqlite3
import tempfile
import unittest
from urllib.error import HTTPError
from urllib.request import Request, urlopen

import editorial
import rust_server


class RealCatalogHttp(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        source_dir = editorial.DATA.resolve()
        if not (source_dir / "prawko.sqlite").is_file():
            raise unittest.SkipTest("Najpierw zaimportuj prawdziwy katalog.")
        cls.temp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls.temp.cleanup)
        cls.folder = Path(cls.temp.name)
        with contextlib.closing(sqlite3.connect(source_dir / "prawko.sqlite")) as src, \
                contextlib.closing(sqlite3.connect(cls.folder / "prawko.sqlite")) as db:
            src.backup(db)
            db.row_factory = sqlite3.Row
            editorial.init(db)
            cls.references = {}
            for ext in (".wmv",".jpg"):
                q = db.execute("""SELECT q.id,q.rev,q.answer,q.media,a.path FROM questions q
                    JOIN assets a ON a.name=q.media
                    WHERE q.active AND a.status='ready' AND LOWER(a.name) LIKE ? LIMIT 1""",("%"+ext,)).fetchone()
                if not q:
                    raise unittest.SkipTest("Przygotuj prawdziwe JPG i MP4 z katalogu.")
                cls.references[ext] = dict(q)
                relative = Path(q["path"])
                (cls.folder / relative).parent.mkdir(parents=True,exist_ok=True)
                shutil.copyfile(source_dir / relative,cls.folder / relative)
            db.commit()
        port = rust_server.available_port()
        log = (cls.folder / "server.log").open("w")
        cls.addClassCleanup(log.close)
        process = rust_server.launch(cls.folder, port, log)
        cls.addClassCleanup(rust_server.stop, process)
        cls.port = port
        cls.base = f"http://127.0.0.1:{port}"

    def api(self,path,body=None):
        data = json.dumps(body).encode() if body is not None else None
        req = Request(self.base+"/api/"+path,data=data,headers={"Content-Type":"application/json"})
        with urlopen(req,timeout=10) as response:
            return json.load(response)

    def test_six_keep_alive_connections_serve_complete_scripts(self):
        with contextlib.ExitStack() as stack:
            clients = [
                stack.enter_context(contextlib.closing(HTTPConnection("127.0.0.1", self.port, timeout=5)))
                for _ in range(6)
            ]
            for client in clients:
                client.connect()
            # Keep all six sockets open while a browser loads and reuses them for modules.
            for script in ("app.js", "session.js"):
                expected = (rust_server.ROOT / "web" / script).read_bytes()
                for client in clients:
                    client.request("GET", "/" + script)
                for client in clients:
                    with client.getresponse() as response:
                        self.assertEqual(response.status, 200)
                        self.assertFalse(response.will_close)
                        self.assertEqual(response.read(), expected)

    def test_http_permissions_and_media_headers(self):
        for req, status in (
            (Request(self.base+"/api/health", headers={"Host":"unlisted.invalid"}), 403),
            (Request(self.base+"/api/admin/report"), 403),
            (Request(self.base+"/api/pool", data=b"{}", headers={"Origin":"http://unlisted.invalid","Content-Type":"application/json"}), 403),
            (Request(self.base+"/api/pool", data=b"{}"), 415),
            (Request(self.base+"/api/unknown"), 404),
        ):
            with self.subTest(path=req.full_url), self.assertRaises(HTTPError) as err:
                urlopen(req, timeout=5)
            self.assertEqual(err.exception.code, status)
        film = self.references[".wmv"]
        path = self.base + "/media/" + film["media"]
        size = (self.folder / film["path"]).stat().st_size
        with urlopen(Request(path, method="HEAD"), timeout=5) as response:
            self.assertEqual(int(response.headers["Content-Length"]), size)
            self.assertEqual(response.headers["Accept-Ranges"], "bytes")
            self.assertEqual(response.read(), b"")
        with self.assertRaises(HTTPError) as err:
            urlopen(Request(path, headers={"Range": f"bytes={size}-"}), timeout=5)
        self.assertEqual(err.exception.code, 416)
        self.assertEqual(err.exception.headers["Content-Range"], f"bytes */{size}")

    def test_jpeg_and_h264_range_and_persistent_question(self):
        for extension,q in self.references.items():
            with self.subTest(media=q["media"]):
                v = self.api("sessions",{"ids":[q["id"]]})
                self.assertEqual(v["question"]["rev"],q["rev"])
                self.assertTrue(v["question"]["mediaReady"])
                req = Request(self.base+v["question"]["mediaUrl"],headers={"Range":"bytes=0-63"})
                with urlopen(req,timeout=10) as stream:
                    self.assertEqual(stream.status,206)
                    packet = stream.read()
                    self.assertEqual(len(packet),64)
                    if extension == ".jpg":
                        self.assertTrue(packet.startswith(bytes.fromhex("ffd8")))
                    else:
                        self.assertIn(b"ftyp",packet)
                path = "sessions/"+v["id"]
                base = {"position":1,"round":1}
                self.api(path+"/event",dict(base,action="ready"))
                feedback = self.api(path+"/event",dict(base,action="submit",choice=q["answer"]))
                self.assertTrue(feedback["feedback"]["correct"])
                self.assertEqual(self.api(path)["feedback"],feedback["feedback"])
                self.assertEqual(self.api(path+"/event",dict(base,action="next"))["status"],"finished")

    def test_real_catalog_exam_and_complete_study_pool(self):
        dash = self.api("dashboard")
        pool = self.api("pool",{})
        self.assertEqual(pool["available"],dash["total"])
        self.assertGreater(pool["available"],1000)
        v = self.api("sessions",{"mode":"exam"})
        self.assertEqual(v["total"],32)
        result = self.api("sessions/"+v["id"]+"/event",{"action":"finish","position":1,"round":1})["result"]
        self.assertEqual(result["maxScore"],74)
        self.assertFalse(result["passed"])
        self.assertEqual(len({entry["question"]["id"] for entry in result["items"]}),32)


if __name__ == "__main__":
    unittest.main()
