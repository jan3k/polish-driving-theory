"""Compatibility entry point for installations that used python3 server.py."""
import os
from pathlib import Path
import shutil
import sys


def main():
    root = Path(__file__).resolve().parent
    os.environ.setdefault("PRAWKO_DATA", str(root / "data"))
    os.environ.setdefault("PRAWKO_WEB", str(root / "web"))
    if binary := shutil.which("prawko"):
        os.execv(binary, [binary, *sys.argv[1:]])
    cargo = shutil.which("cargo")
    if cargo:
        os.execv(cargo, [cargo, "run", "--release", "--locked", "--manifest-path",
                         str(root / "Cargo.toml"), "--", *sys.argv[1:]])
    for profile in ("release", "debug"):
        binary = root / "target" / profile / "prawko"
        if binary.is_file():
            os.execv(binary, [str(binary), *sys.argv[1:]])
    sys.exit("Uruchom aplikację przez Docker Compose lub zbuduj serwer poleceniem cargo build --release --locked.")


if __name__ == "__main__":
    main()
