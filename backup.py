import argparse
from contextlib import closing
from pathlib import Path
import shutil
import sqlite3

from editorial import DATA


def backup(target):
    target = target.resolve()
    if DATA.resolve() in (target, *target.parents):
        raise ValueError("Wybierz nowy katalog poza aktywnym katalogiem danych.")
    target.mkdir(parents=True, exist_ok=False)
    marker = target / ".incomplete"
    marker.touch()
    with (
        closing(
            sqlite3.connect(
                f"file:{DATA.resolve() / 'prawko.sqlite'}?mode=ro", uri=True
            )
        ) as src,
        closing(sqlite3.connect(target / "prawko.sqlite")) as dst,
    ):
        src.backup(dst, pages=256)
        versions = dst.execute(
            "SELECT original_path,path FROM asset_versions"
        ).fetchall()
        if dst.execute("PRAGMA quick_check").fetchone()[0] != "ok":
            raise ValueError("SQLite nie potwierdził integralności kopii.")
    for rel in sorted({p for pair in versions for p in pair if p}):
        location = (DATA / rel).resolve()
        if DATA.resolve() not in location.parents:
            raise ValueError("Ścieżka w bazie wykracza poza dane.")
        out = target / rel
        out.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(location, out)
    if (DATA / "sources").exists():
        shutil.copytree(DATA / "sources", target / "sources")
    for name in (
        "source-check.json",
        "import-report.json",
        "editorial-queue.json",
        "law-check.json",
    ):
        if (DATA / name).exists():
            shutil.copy2(DATA / name, target / name)
    marker.unlink()
    print("Zapisano spójną kopię:", target)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(
        description="Kopia spójnego stanu SQLite i wszystkich wersji materiałów do nowego katalogu."
    )
    parser.add_argument("nowy_katalog", type=Path)
    backup(parser.parse_args().nowy_katalog)
