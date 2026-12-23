#!/usr/bin/env python3
"""Rename the shown names of the suite: "Galaxy <App>" -> "Cosmos <App>".

    python3 cosmos_rename.py <folder>            show what would change
    python3 cosmos_rename.py <folder> --write    change it

Left alone on purpose, because installed copies, paired phones and saved files depend on it:
  * names in one word: GalaxyFiles.exe, GalaxyStudio (data folder, registry), galaxy_update, com.galaxystudio.*
  * names inside a path (after / or \\, or joined on as a folder): Downloads\\Galaxy Share, Pictures\\Galaxy Select
  * sign-in, default-app and firewall entry names (RUN_VALUE, REG_NAME, RULE)
  * Samsung's own products: Galaxy Book, Buds, Tab, Watch, Z, S ...
Running it twice changes nothing more.
"""
import os, re, sys
SKIP_DIRS = {"third_party", "vendor", "target", ".git", "licences", "german"}
SKIP_FILES = {"cosmos_rename.py", "Cargo.lock"}
SAMSUNG = r"Book\d*|Buds\d*|Tab|Watch\d*|Z|S\d*|Flip\d*|Fold\d*|A\d+|Note|Store|Wearable|phones?|tablets?|laptops?"
KEEP_LINE = re.compile(r"RUN_VALUE\b.*=|REG_NAME\b.*=|\bRULE\b.*=|FIREWALL_RULE\b.*=|COSMOS-KEEP|OLD_NAME")
KEEP = re.compile(
    r"(?<=::)Galaxy "                              # a name in the code: Junk::Galaxy
    r"|(?<=[\\/])Galaxy (?!Studio\b(?=[^\\/\"']*\())"      # in a path
    r"|join\(\"Galaxy |with_file_name\(\"Galaxy |Some\(\(\"Galaxy "
    r"|Galaxy Studio(?= Key)|Galaxy Studio(?=[\\/])|Galaxy Suite(?=[\\/])|Galaxy Share(?=/)"
    r"|registeredAppUser=Galaxy|Galaxy orange"
    r"|Galaxy (?=(?:" + SAMSUNG + r")\b)")
def convert(text):
    out = []
    for line in text.split("\n"):
        if "Galaxy" in line and not KEEP_LINE.search(line):
            kept = []
            def hold(m): kept.append(m.group(0)); return "\0%d\0" % (len(kept) - 1)
            line = KEEP.sub(hold, line)
            line = re.sub(r"\bGalaxy (?=[A-Za-z{&])", "Cosmos ", line)
            line = re.sub(r'"Galaxy "', '"Cosmos "', line)
            line = re.sub("\0(\\d+)\0", lambda m: kept[int(m.group(1))], line)
        out.append(line)
    return "\n".join(out)
def main():
    root, write, n = sys.argv[1], "--write" in sys.argv, 0
    for d, dirs, files in os.walk(root):
        dirs[:] = [x for x in dirs if x not in SKIP_DIRS]
        for f in files:
            p = os.path.join(d, f)
            if f in SKIP_FILES or os.path.islink(p): continue
            b = open(p, "rb").read()
            if b"Galaxy" not in b or b"\0" in b: continue
            try: t = b.decode("utf-8")
            except UnicodeDecodeError: continue
            new = convert(t)
            if new != t:
                n += 1
                if write: open(p, "wb").write(new.encode("utf-8"))
                else: print(p)
    print(n, "files", "changed" if write else "would change")
main()
