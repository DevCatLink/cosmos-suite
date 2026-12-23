#!/usr/bin/env python3
"""Finds personal details in files that are about to go public (names, login, home address, key file).
Looks inside zip, tar and gz archives too, and for UTF-16 text in programs.

  python3 -I private_details.py <folder or file>...     lists the hits, exit code 1 if there are any"""
import gzip, io, os, re, sys, tarfile, zipfile

# Your own words (names, logins, addresses) stay out of the source: one regular expression per line in the
# file named by COSMOS_PRIVATE_WORDS, outside this folder.
DETAILS = {"private key": [r"BEGIN [A-Z ]*PRIVATE KEY"], "Windows user name": [r"C:\\Users\\(?!Public|Default|Me\b|x\b|%)[A-Za-z0-9._-]+\\AppData"]}
_words = os.environ.get("COSMOS_PRIVATE_WORDS")
if _words:
    DETAILS["own word"] = [w for w in open(_words, encoding="utf-8").read().split("\n") if w.strip()]
_ALL = [(what, re.compile(p.encode(), re.I)) for what, ps in DETAILS.items() for p in ps]


def _text(data):
    # UTF-16 text in programs: drop the zero bytes and look again
    return data, data.replace(b"\0", b"") if b"\0" in data else b""


def scan(name, data, depth=0):
    """[(path, kind, what)]: kind is how-to, exe, archive or other."""
    low, hits = name.lower(), []
    kind = "exe" if low.endswith((".exe", ".dll", ".com")) else "how-to" if low.endswith((".md", ".txt")) else "other"
    # (packed bytes match short words by chance; what is inside an archive is looked at below)
    packed = data[:4] == b"PK\3\4" or data[:2] == b"\x1f\x8b"
    for view in () if packed else _text(data):
        hits += [(name, kind, what) for what, rx in _ALL if rx.search(view)]
    if depth < 4:
        inner = []
        if data[:4] == b"PK\3\4":
            with zipfile.ZipFile(io.BytesIO(data)) as z:
                inner = [(n, z.read(n)) for n in z.namelist() if not n.endswith("/")]
        elif data[:2] == b"\x1f\x8b" or low.endswith((".tar", ".tar.xz")):
            try:
                with tarfile.open(fileobj=io.BytesIO(data)) as t:
                    inner = [(m.name, t.extractfile(m).read()) for m in t if m.isfile()]
            except tarfile.TarError:
                inner = [("(unpacked)", gzip.decompress(data))] if data[:2] == b"\x1f\x8b" else []
        for n, d in inner:
            hits += [(f"{name} > {p}", "archive", what) for p, _, what in scan(n, d, depth + 1)]
    return sorted(set(hits))


def main(paths):
    hits = []
    for top in paths:
        files = [top] if os.path.isfile(top) else [os.path.join(d, n) for d, _, ns in os.walk(top, followlinks=True) for n in ns]
        for p in sorted(files):
            hits += scan(os.path.relpath(p, os.path.dirname(top.rstrip("/"))), open(p, "rb").read())
    for path, kind, what in hits:
        print(f"{kind:8} {what:18} {path}")
    return 1 if hits else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
