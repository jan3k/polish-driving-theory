"""Start the compiled backend against a test directory and wait for its health check."""
import json
import os
from pathlib import Path
import socket
import subprocess
import time
from urllib.request import urlopen


ROOT = Path(__file__).resolve().parents[1]


def available_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def launch(data, port, log, *, web=None, binary=None):
    binary = binary or os.environ.get("PRAWKO_TEST_BIN") or ROOT / "target/debug/prawko"
    env = {**os.environ, "PRAWKO_DATA": str(data), "PRAWKO_WEB": str(web or ROOT / "web")}
    env.pop("PRAWKO_ADMIN_TOKEN", None)
    process = subprocess.Popen([str(binary), "--host", "127.0.0.1", "--port", str(port)],
                               cwd=ROOT, env=env, stdout=log, stderr=log)
    try:
        for _ in range(120):
            if process.poll() is not None:
                break
            try:
                with urlopen(f"http://127.0.0.1:{port}/api/health",timeout=1) as response:
                    if json.load(response)["ok"]:
                        return process
            except OSError:
                time.sleep(.1)
        raise RuntimeError(Path(log.name).read_text())
    except BaseException:
        stop(process)
        raise


def stop(process):
    if process and process.poll() is None:
        process.terminate()
        process.wait(timeout=10)
