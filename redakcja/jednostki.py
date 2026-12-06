"""Kontrola hierarchii przytoczonych jednostek w wyciągu z tekstu aktu."""

from functools import lru_cache
import re

ARTICLE = re.compile(r"^[ \t]*(Art\.|§)\s*(\d+[a-z]*)\s*\.", re.I | re.M)
LEVEL = {"art.": 0, "§": 0, "ust.": 1, "paragraf": 1, "pkt": 2, "lit.": 3}
TOKEN = re.compile(r"(art\.|§|ust\.|pkt|lit\.|paragraf|\d+[a-z]*|\b[a-z]\b)", re.I)


@lru_cache(maxsize=24)
def sections(text):
    starts = []
    offset = 0
    quote_depth = 0
    for line in text.splitlines(keepends=True):
        if not quote_depth:
            match = ARTICLE.match(text, offset)
            if match:
                starts.append(match)
        # Paragraf zapisany wewnątrz przytoczonego nowego brzmienia
        # przepisu należy do cytatu, a nie do struktury aktu zmieniającego.
        quote_depth = max(0, quote_depth + line.count("„") - line.count("”"))
        offset += len(line)
    result = {}
    for ix, match in enumerate(starts):
        key = (match[1].casefold(), match[2])
        end = starts[ix + 1].start() if ix + 1 < len(starts) else len(text)
        result.setdefault(key, []).append(text[match.end() : end].lstrip())
    return result


def subunit(blocks, level, number):
    marker = {
        1: r"(?:§\s*)?(\d+[a-z]*)\s*\.",
        2: r"(\d+[a-z]*)\s*\)",
        3: r"([a-z])\s*\)",
    }[level]
    pattern = re.compile(r"^[ \t]*" + marker, re.M | re.I)
    children = []
    for block in blocks:
        matches = list(pattern.finditer(block))
        for ix, m in enumerate(matches):
            if m[1].lower() == number:
                end = matches[ix + 1].start() if ix + 1 < len(matches) else len(block)
                children.append(block[m.end() : end].lstrip())
    return children


def validate(text, citation):
    # W historycznych zapisach „art. 19 ust. 1 i 20 ust. 3” drugi człon
    # pomija powtórzenie słowa „art.”.
    citation = re.sub(
        r"\b(i|oraz)\s+(\d+[a-z]*)\s+(?=ust\.)", r"\1 art. \2 ", citation, flags=re.I
    )
    if citation.lower().startswith("§"):
        citation = citation.replace("art. ", "§ ")
    tree = sections(text)
    blocks = [[], [], [], []]
    label = None
    level = None
    active = False
    expecting_number = False
    for match in TOKEN.finditer(citation.casefold()):
        value = match[0]
        if value in LEVEL:
            label, level = value, LEVEL[value]
            expecting_number = True
        elif value == "i" and not (level == 3 and expecting_number):
            continue
        else:
            if level is None:
                raise ValueError("Brak głównej jednostki w cytowaniu: " + citation)
            if level == 0:
                blocks[0] = tree.get((label, value), [])
            else:
                parent = next(
                    (blocks[i] for i in reversed(range(level)) if blocks[i]), []
                )
                blocks[level] = subunit(parent, level, value)
            for child in range(level + 1, 4):
                blocks[child] = []
            expecting_number = False
            if not blocks[level]:
                raise ValueError(
                    f"Nie potwierdzono jednostki {label} {value} w źródle: {citation}"
                )
            active = True
    if not active or expecting_number:
        raise ValueError("Cytowanie wymaga artykułu lub paragrafu.")
