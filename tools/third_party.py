#!/usr/bin/env python3
"""Writes THIRD-PARTY-LICENSES.txt for one app: every library compiled into it, with the licence texts.

  python3 -I tools/third_party.py <x64|arm64> <app folder name> <output folder>

Reads the crates that Cargo.lock names from Cargo's own download folder, so build the app first."""
import hashlib, json, os, re, subprocess, sys

ROOT = os.path.dirname(os.path.dirname(os.path.realpath(__file__)))
TARGETS = {"x64": "x86_64-pc-windows-gnullvm", "arm64": "aarch64-pc-windows-gnullvm"}
FOLDERS = {"display": ["display/windows"], "taskbar": ["taskbar", "taskbar-guard"], "index": ["index", "find"]}
LICENCE = re.compile(r"(un)?licen[cs]e|copying|copyright|notice", re.I)
WEBVIEW2 = ("chat", "lounge", "messenger", "music")
GL = ("video", "motion")
# crates that leave their licence text with another crate of the same project
SIBLING = {"alloc-stdlib": "alloc-no-stdlib"}


def read(path):
    with open(path, encoding="utf-8", errors="replace") as f:
        return f.read().replace("\r\n", "\n").strip()


def crates(platform, app):
    """{(name, version): package} of everything from crates.io or git that is compiled into the app."""
    found = {}
    for folder in FOLDERS.get(app, [app]):
        cmd = ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", TARGETS[platform]]
        cmd += ["--features", "gui"] if app == "galaxy-update" else []
        meta = json.loads(subprocess.run(cmd, cwd=os.path.join(ROOT, "apps", folder), stdout=subprocess.PIPE, check=True).stdout)
        packages = {p["id"]: p for p in meta["packages"]}
        nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
        todo, seen = [meta["resolve"]["root"]], set()
        while todo:
            i = todo.pop()
            if i in seen:
                continue
            seen.add(i)
            # (normal dependencies only: build and test tools don't end up in the program)
            todo += [d["pkg"] for d in nodes[i]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
        for p in (packages[i] for i in seen):
            if p["source"]:
                found[p["name"], p["version"]] = p
    return found


def texts(folder):
    """The licence texts in a crate's folder, also in a LICENSES folder."""
    out = []
    for name in sorted(os.listdir(folder)):
        path = os.path.join(folder, name)
        if not LICENCE.match(name):
            continue
        if os.path.isdir(path):
            out += [read(os.path.join(path, n)) for n in sorted(os.listdir(path)) if os.path.isfile(os.path.join(path, n))]
        elif not name.endswith((".rs", ".py")):
            out.append(read(path))
    return [t for t in out if t]


def main(platform, app, out):
    sysroot = subprocess.run(["rustc", "--print", "sysroot"], stdout=subprocess.PIPE, text=True, check=True).stdout.strip()
    std = os.path.join(sysroot, "lib/rustlib/src/rust/library/backtrace")
    docs = os.path.join(ROOT, "docs/licences")
    # (for the crates that name one of these licences but don't bring its text)
    generic = {k: os.path.join(docs, k + ".txt") for k in ("MIT", "BSL-1.0", "CC0-1.0")} | {"Apache-2.0": os.path.join(std, "LICENSE-APACHE")}
    parts, shown, number = [], [], {}

    def cite(found):
        nums = []
        for t in found:
            key = hashlib.sha256(re.sub(r"\s+", " ", t).encode()).digest()
            if key not in number:
                number[key] = len(number) + 1
                shown.append(t)
            nums.append(number[key])
        return ", ".join(map(str, sorted(set(nums))))

    parts.append(f"libunwind.dll, compiler runtime (LLVM)\n    Apache-2.0 WITH LLVM-exception; https://llvm.org; text {cite([read(os.path.join(docs, 'llvm.txt'))])}")
    parts.append(f"Rust standard library\n    MIT OR Apache-2.0; https://github.com/rust-lang/rust; text {cite(texts(std))}")
    parts.append(f"mingw-w64 runtime\n    ZPL-2.1 and others; https://www.mingw-w64.org; text {cite([read(os.path.join(docs, 'mingw-w64.txt'))])}")
    if app in WEBVIEW2:
        parts.append(f"WebView2Loader.dll (Microsoft)\n    BSD style; https://aka.ms/webview2; text {cite([read(os.path.join(docs, 'webview2.txt'))])}")
    if app in GL:
        parts.append(f"gl-transitions\n    MIT; https://gl-transitions.com; text {cite([read(os.path.join(ROOT, 'apps/common/gl-transitions/assets/LICENSE-gl-transitions'))])}")
    missing = []
    all_crates = crates(platform, app)
    for (name, version), p in sorted(all_crates.items()):
        licence = p["license"] or "see text"
        found = texts(os.path.dirname(p["manifest_path"]))
        if not found and name in SIBLING:
            found = [t for (n, _), q in all_crates.items() if n == SIBLING[name] for t in texts(os.path.dirname(q["manifest_path"]))]
        if not found:
            found = [read(path) for k, path in generic.items() if k in licence]
        if not found:
            missing.append(f"{name} {version} ({licence})")
        by = ", ".join(re.sub(r"\s*<[^>]*>", "", a) for a in p["authors"])
        parts.append(f"{name} {version}\n    {licence}; https://crates.io/crates/{name}/{version}" + (f"; by {by}" if by else "") + f"; text {cite(found)}")
    if missing:
        sys.exit("no licence text for " + ", ".join(missing))
    with open(os.path.join(out, "THIRD-PARTY-LICENSES.txt"), "w", encoding="utf-8", newline="\r\n") as f:
        f.write("This program is part of Cosmos Suite, free software under the GPL v3 (LICENSE.txt). Its source:\n"
                "https://github.com/DevCatLink/cosmos-suite\n\n"
                "It contains the following work of others. Each entry names its licence, where its source is,\n"
                "and the numbers of the licence texts below. Where two licences are offered, either one applies.\n"
                "Other files here with licences in their names cover further parts.\n\n")
        f.write("\n".join(parts) + "\n")
        for n, t in enumerate(shown, 1):
            f.write(f"\n\n======== Text {n} ========\n\n{t}\n")


if __name__ == "__main__":
    if len(sys.argv) != 4 or sys.argv[1] not in TARGETS:
        sys.exit(__doc__)
    main(*sys.argv[1:])
