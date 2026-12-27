#!/usr/bin/env python3
"""Packs the x64 app builds into the setup: payload/payload.bin (one xz stream per app) and
payload/index.json (what's where), read by src/payload.rs. Build the apps first
(tools/build-all.sh x64), then this, then this crate for x86_64-pc-windows-gnullvm.

  python3 -I tools/pack.py              check and pack every app; stops if one is missing or broken
  python3 -I tools/pack.py --partial    pack the good ones, list the rest
  python3 -I tools/pack.py --dry-run    only check, write nothing
  python3 -I tools/pack.py --allow-private   pack although personal details were found (never give that away)
  python3 -I tools/pack.py --check X    check one finished exe (x64, no DLL missing)

The app folders (out/x64, or $GALAXY_APPS) are only read, never changed. Optional: $GALAXY_APK (tablet app that
goes with Cosmos Display), $GALAXY_UPDATES (newer app sources, for the version check), $GALAXY_PUBLISH (also lay
out "<App>-<version>/" there for `GalaxyUpdate --publish ... --platform x64`).
Each app stream unpacks to [u16 LE name length][name][u64 LE size][bytes] records."""
import io, json, lzma, os, re, shutil, struct, sys, tarfile, zipfile
from concurrent.futures import ProcessPoolExecutor

HERE = os.path.dirname(os.path.realpath(__file__))
PAYLOAD = os.path.join(HERE, "..", "payload")
SRC = os.path.realpath(os.path.join(HERE, "..", "..", ".."))
APPS_DIR = os.environ.get("GALAXY_APPS", os.path.join(SRC, "out", "x64"))
MINGW = os.environ.get("GALAXY_MINGW", "/opt/llvm-mingw/x86_64-w64-mingw32")
APK, UPDATES, PUBLISH = (os.environ.get(k) for k in ("GALAXY_APK", "GALAXY_UPDATES", "GALAXY_PUBLISH"))
# app id -> crate folder ; ids as in src/catalog.rs / Cosmos Update's suite::APPS
CRATES = {
    "Video": "apps/video", "Gallery": "apps/gallery", "Photo": "apps/photo", "Motion": "apps/motion", "Files": "apps/files",
    "Settings": "apps/settings", "Taskbar": "apps/taskbar", "Desktop": "apps/desktop", "Chat": "apps/chat",
    "Select": "apps/select", "Share": "apps/share", "Mail": "apps/mail", "Index": "apps/index", "Record": "apps/record",
    "Display": "apps/display/windows", "Tasks": "apps/tasks", "Play": "apps/play", "Update": "apps/galaxy-update",
    "Messenger": "apps/messenger", "Write": "apps/write", "Notes": "apps/notes", "Trade": "apps/trade",
}
# further exes that belong to an app (all others beside its own are left out)
MORE_EXES = {"Index": {"GalaxyFind.exe"}, "Taskbar": {"GalaxyShellGuard.exe"}, "Chat": {"GalaxyAI.exe", "GalaxyAIEngine.exe", "GalaxyAIEngineGPU.exe", "GalaxyAIEngineDraw.exe", "GalaxyAIEngineDrawGPU.exe"}}
# packed when it is there, but the setup doesn't wait for it
OPTIONAL = {"Write", "Notes", "Trade"}
# names the crates build under -> names that ship
RENAME = {("Update", "GalaxyUpdateCli.exe"): "GalaxyUpdate.com", ("Video", "splice-rs.exe"): "GalaxyVideo.exe"}
# files that belong to an app but aren't built: used when its folder doesn't bring them itself
FROM_SOURCE = {
    "Play": {"LICENSE.txt": "apps/play/LICENSE.txt", "THIRD-PARTY.txt": "apps/play/dist/THIRD-PARTY.txt", "SOURCE.txt": "apps/play/dist/SOURCE.txt"},
    "Share": {"LICENSE.txt": "apps/share/dist/LICENSE.txt", "THIRD-PARTY-NOTICES.txt": "apps/share/dist/THIRD-PARTY-NOTICES.txt"},
    "Taskbar": {"identity": "apps/taskbar/identity"},
}
if APK:
    FROM_SOURCE["Display"] = {"GalaxyDisplay.apk": APK}
NOT_SHIPPED = re.compile(r"\.(pdb|d|log|sha256|tmp|old)$|\.new\.exe$|(^|/)(source|target)/", re.I)


# ---------------------------------------------------------------- looking into an exe (same rules as galaxy-update/src/exe_version.rs)


def tidy(v):
    p = v.split(".")
    return ".".join(p[:3]) if len(p) == 4 and p[3] == "0" else v


def exe_version(app, b):
    for key in ("ProductVersion", "FileVersion"):
        needle, at = key.encode("utf-16-le") + b"\0\0", -1
        while (at := b.find(needle, at + 1)) >= 0:
            raw = b[at + len(needle):at + len(needle) + 80]
            text = raw[: len(raw) & ~1].decode("utf-16-le", "replace").lstrip("\0").split("\0")[0].strip()
            if re.fullmatch(r"\d+(\.\d+){1,3}", text):
                return tidy(text)
    found = lambda pre: {m.group(1).decode() for m in re.finditer(pre + rb"(\d+\.\d+\.\d+)(?![\d.])", b)}
    for s in (found(rb"(?<![\\/])" + app.encode()), found(rb"Version ")):
        if len(s) == 1:
            return s.pop()
    return None


def pe(b):
    """(machine, imported DLL names) of a PE file."""
    if b[:2] != b"MZ":
        return 0, []
    h = struct.unpack_from("<I", b, 0x3C)[0]
    machine, nsec = struct.unpack_from("<HH", b, h + 4)
    optsize = struct.unpack_from("<H", b, h + 20)[0]
    opt = h + 24
    secs = [struct.unpack_from("<IIII", b, opt + optsize + 40 * i + 8) for i in range(nsec)]  # vsize, va, rawsize, raw
    def off(rva):
        for vs, va, rs, raw in secs:
            if va <= rva < va + max(vs, rs):
                return rva - va + raw
        return None
    imp = struct.unpack_from("<I", b, opt + 112 + 8)[0]
    names, p = [], off(imp) if imp else None
    while p is not None:
        d = struct.unpack_from("<5I", b, p)
        if not d[3]:
            break
        n = off(d[3])
        names.append(b[n:b.index(b"\0", n)].decode("ascii", "replace"))
        p += 20
    return machine, names


# Windows 11 DLLs the windows crate links directly, for which mingw has no import library
WINDOWS = {"combase", "coremessaging", "twinapi", "dcomp", "icu", "directml"}


def system_dll(name):
    n = name.lower()
    stem = n.rsplit(".", 1)[0]
    # mingw has an import library for every Windows DLL; its own runtime DLLs are all called lib….dll
    return n.startswith(("api-ms-win-", "ext-ms-")) or stem in WINDOWS or (not stem.startswith("lib") and stem != "webview2loader" and any(
        os.path.exists(os.path.join(MINGW, "lib", f"lib{x}.a")) for x in (stem, n)))


def problems(files):
    """What would stop these files (name -> bytes) from running on the desktop PC."""
    out, have = [], {n.lower() for n in files}
    for n, b in files.items():
        if not n.lower().endswith((".exe", ".dll", ".com")):
            continue
        machine, dlls = pe(b)
        if machine != 0x8664:
            out.append(f"{n} isn't x64 (machine {machine:#x})")
            continue
        out += [f"{n} needs {d}, which isn't there" for d in dlls if d.lower() not in have and not system_dll(d)]
    return out


# ---------------------------------------------------------------- collecting

def toml_field(t, field):
    m = re.search(r'^\[package\][^\[]*?^' + field + r'\s*=\s*"([^"]+)"', t, re.M | re.S)
    return m.group(1) if m else ""


def crate_versions(app):
    """The app's versions in the source, newest first (with $GALAXY_UPDATES also those of the sources there)."""
    here = os.path.join(SRC, CRATES[app], "Cargo.toml")
    texts = [open(here, encoding="utf-8").read()] if os.path.isfile(here) else []
    name = toml_field(texts[0], "name") if texts else "galaxy-" + app.lower()
    for rel, p in tree(os.path.join(UPDATES, "Galaxy" + app)) if UPDATES else ():
        if os.path.basename(rel) == "Cargo.toml":
            texts.append(open(p, encoding="utf-8").read())
        elif rel.endswith((".tar.gz", ".tgz")):
            with tarfile.open(p) as t:
                texts += [t.extractfile(m).read().decode() for m in t if m.isfile() and os.path.basename(m.name) == "Cargo.toml"]
    vs = [toml_field(t, "version") for t in texts if toml_field(t, "name") == name]
    return sorted(set(vs) or {"0.0.0"}, key=lambda v: [int(x) for x in re.findall(r"\d+", v)], reverse=True)


def play_source():
    """GPL-3.0: Cosmos Play ships its complete corresponding source."""
    skip = lambda ti: None if ("/target" in ti.name or "/.git" in ti.name) else ti
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w:gz") as t:
        t.add(os.path.join(SRC, "apps/play"), arcname="play", filter=skip)
        for sub in ["src", "keys", "assets", "Cargo.toml", "Cargo.lock", "build.rs", ".cargo"]:
            t.add(os.path.join(SRC, "apps/galaxy-update", sub), arcname="galaxy-update/" + sub, filter=skip)
        t.add(os.path.join(SRC, "apps/common"), arcname="common", filter=skip)
    return buf.getvalue()


def tree(folder):
    for d, _, names in os.walk(folder):
        for n in names:
            p = os.path.join(d, n)
            yield os.path.relpath(p, folder).replace(os.sep, "/"), p


def collect(app):
    """The files of one app (name -> bytes), its version, and what's wrong / worth knowing."""
    folder, stem = os.path.join(APPS_DIR, "Galaxy" + app), "Galaxy" + app
    bad, info, files = [], [], {}
    if not os.path.isdir(folder):
        return files, "", ["not built yet"], info
    for rel, p in sorted(tree(folder)):
        dest = RENAME.get((app, rel), rel)
        if NOT_SHIPPED.search(rel):
            continue
        # only this app's own exes (a crate may build test tools too)
        if rel.lower().endswith(".exe") and not dest.lower().startswith(stem.lower()) and rel not in MORE_EXES.get(app, ()):
            info.append(f"left out {rel}")
            continue
        if app == "Taskbar" and rel == "identity.zip":
            # comes as a zip because the shared folder changes loose PNG files
            with zipfile.ZipFile(p) as z:
                for n in z.namelist():
                    if n.startswith("identity/") and not n.endswith("/") and ".." not in n:
                        files[n] = z.read(n)
            continue
        files[dest] = open(p, "rb").read()
    # an app folder may hold backups of older versions: they must not go into the setup or online
    bad += [f"backup left in the folder: {n}" for n in files if re.search(r"(^|/)(backup|old)[^/]*/|\.(bak|orig)$", n, re.I)]
    if stem + ".exe" not in files:
        return files, "", [f"no {stem}.exe yet"], info
    for name, src in FROM_SOURCE.get(app, {}).items():
        src = os.path.join(SRC, src)
        if os.path.isdir(src):
            for rel, p in tree(src):
                files.setdefault(f"{name}/{rel}", open(p, "rb").read())
        elif os.path.isfile(src):
            files.setdefault(name, open(src, "rb").read())
        else:
            info.append(f"no {name}")
    if app == "Play" and "GalaxyPlay-source.tar.gz" not in files:
        files["GalaxyPlay-source.tar.gz"] = play_source()
        info.append("source archive made from this copy of the source")
    bad += problems(files)
    exe = files[stem + ".exe"]
    key = open(os.environ.get("COSMOS_UPDATE_KEY") or os.path.join(SRC, "apps/galaxy-update/keys/update_public.key"), "rb").read()
    if app == "Update" and key not in exe:
        bad.append("the update key isn't compiled in")
    crates = crate_versions(app)
    crate = crates[0]
    ver = exe_version(app, exe)
    if ver is None:
        # the source may already be newer than this build: take the newest version that is really in the exe
        # (not the version of a library in a path like "vello-0.4.0/")
        there = [v for v in crates if re.search(rb"(?<![-\d])(?<!\d\.)" + re.escape(v.encode()) + rb"(?![\d.])", exe)]
        if not there:
            bad.append(f"none of the source's versions ({', '.join(crates)}) is in the exe")
        elif there[0] != crate:
            info.append(f"the source is already at {crate}")
        crate = there[0] if there else crate
        # Taskbar counts a fourth number that Cargo can't hold: 0.3.4 -> 0.3.4.2
        full = {m.decode() for m in re.findall(re.escape(crate.encode()) + rb"\.\d+(?![\d.])", exe)}
        ver = full.pop() if len(full) == 1 else crate
        info.append("version text found in the exe" if ver == crate else f"{ver} found in the exe")
    elif ver != crate:
        info.append(f"but the newest source says {crate}")
    return files, ver, bad, info


def blob(files):
    raw = bytearray()
    for name, data in sorted(files.items()):
        n = name.encode("utf-8")
        raw += struct.pack("<H", len(n)) + n + struct.pack("<Q", len(data)) + data
    return bytes(raw)


def squeeze(raw):
    return lzma.compress(raw, format=lzma.FORMAT_XZ, check=lzma.CHECK_CRC64, preset=8)


def private_details(app, files):
    """Personal details in an app's files (tools/private_details.py): "exe: login name", ..."""
    sys.path.insert(0, os.path.join(SRC, "tools"))
    from private_details import scan
    return sorted({f"{kind}: {what}" for n, b in files.items() for _, kind, what in scan(n, b)})


def main(argv):
    if "--check" in argv:
        path = argv[argv.index("--check") + 1]
        bad = problems({os.path.basename(path): open(path, "rb").read()})
        print("\n".join(bad) or f"{os.path.basename(path)}: x64, starts without extra DLLs")
        return 1 if bad else 0
    ready, failed = [], []
    for app in CRATES:
        files, ver, bad, info = collect(app)
        print(f"{'--' if bad else 'ok'} {app:10} {ver:8} {sum(map(len, files.values()))/1048576:7.1f} MB  {'; '.join(bad + info)}", flush=True)
        if bad:
            if not (app in OPTIONAL and not files):
                failed.append(app)
        else:
            ready.append((app, ver, files))
    print(f"{len(ready)} apps ready" + (f", waiting for: {', '.join(failed)}" if failed else ""))
    with ProcessPoolExecutor(min(4, os.cpu_count() or 1)) as pool:
        found = {a: h for (a, _, _), h in zip(ready, pool.map(private_details, [a for a, _, _ in ready], [f for _, _, f in ready])) if h}
    for app, hits in found.items():
        print(f"PRIVATE {app}: {', '.join(hits)}")
    if found and "--allow-private" not in argv:
        print("stopped: personal details found (tools/private_details.py lists the files)")
        return 1
    if "--dry-run" in argv:
        return 0
    if failed and "--partial" not in argv:
        return 1
    if not ready:
        return 1
    os.makedirs(PAYLOAD, exist_ok=True)
    index, offset, tmp = {"apps": [], "extras": []}, 0, os.path.join(PAYLOAD, "payload.bin.tmp")
    raws = [blob(f) for _, _, f in ready]
    with open(tmp, "wb") as out, ProcessPoolExecutor(min(4, os.cpu_count() or 1)) as pool:
        for (app, ver, files), raw, packed in zip(ready, raws, pool.map(squeeze, raws)):
            out.write(packed)
            index["apps"].append({"id": app, "version": ver, "offset": offset, "clen": len(packed), "ulen": len(raw)})
            offset += len(packed)
            if PUBLISH:
                rel = os.path.join(PUBLISH, f"{app}-{ver}")
                shutil.rmtree(rel, ignore_errors=True)
                for n, data in files.items():
                    p = os.path.join(rel, n)
                    os.makedirs(os.path.dirname(p), exist_ok=True)
                    with open(p, "wb") as f:
                        f.write(data)
    os.replace(tmp, os.path.join(PAYLOAD, "payload.bin"))
    with open(os.path.join(PAYLOAD, "index.json"), "w") as f:
        json.dump(index, f, indent=1)
    print(f"payload: {offset/1048576:.1f} MB")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
