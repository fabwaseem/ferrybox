# SPDX-License-Identifier: AGPL-3.0-only
# Copyright (C) 2026 Waseem Anjum
"""Writes the notices of everything that ships in the app, for every system it is built for.

python scripts/notices.py           writes THIRD-PARTY-NOTICES.txt
python scripts/notices.py --check   only checks the licences and that the file is up to date

It fails when a part has a licence that is not on the list of those that may go into an AGPL-3.0 program.
"""
import json, pathlib, re, shutil, subprocess, sys

TARGETS = ["x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu", "x86_64-apple-darwin", "aarch64-apple-darwin"]
FITS = {
    "MIT", "MIT-0", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "0BSD", "ISC", "Zlib", "Unicode-3.0", "Unicode-DFS-2016",
    "CC0-1.0", "BSL-1.0", "Unlicense", "CDLA-Permissive-2.0", "MPL-2.0", "OFL-1.1", "NCSA",
    "LGPL-2.1-or-later", "LGPL-3.0-or-later", "GPL-3.0-or-later", "AGPL-3.0-only",
}


def fits(licence: str) -> bool:
    """One choice of an OR is enough, every part of an AND is needed."""
    text = re.sub(r"\s+WITH\s+LLVM-exception", "", licence).replace("/", " OR ")
    words = re.findall(r"\(|\)|[^\s()]+", text)
    expr = " ".join(w.lower() if w in ("AND", "OR") else w if w in "()" else str(w in FITS) for w in words)
    return bool(eval(expr, {"__builtins__": {}}))  # only True, False, and, or and brackets are left


root = pathlib.Path(__file__).resolve().parent.parent
run = lambda *a, cwd: subprocess.run(a, cwd=cwd, capture_output=True, encoding="utf8", check=True).stdout
meta = {(p["name"], p["version"]): p for p in json.loads(run("cargo", "metadata", "--format-version", "1", "--locked", cwd=root / "src-tauri"))["packages"]}
tree = "\n".join(run("cargo", "tree", "--locked", "-e", "normal", "--target", t, "--prefix", "none", "-f", "{p}", cwd=root / "src-tauri") for t in TARGETS)
parts = []
for name, version in sorted({(m[1], m[2]) for m in re.finditer(r"^(\S+) v(\S+)", tree, re.M)}):
    if name == "ferrybox":
        continue
    p = meta[name, version]
    parts.append((name, version, p["license"] or f"see {p['license_file']}", p["repository"] or "", ", ".join(re.sub(r"\s*<[^>]*>", "", a) for a in p["authors"]), pathlib.Path(p["manifest_path"]).parent))
npm = json.loads(run(shutil.which("pnpm"), "licenses", "list", "--prod", "--json", cwd=root))
for licence, packages in npm.items():
    for p in packages:
        for version, path in zip(p["versions"], p["paths"]):
            parts.append((p["name"], version, licence, p.get("homepage") or "", p.get("author") or "", pathlib.Path(path)))

texts: dict[str, list[str]] = {}
without = []
for name, version, licence, _, _, folder in parts:
    files = [f for f in sorted(folder.iterdir()) if f.is_file() and re.match(r"(licen[cs]e|copying|notice|unlicense|copyright)", f.name, re.I)]
    for f in files:
        text = f.read_text(encoding="utf8", errors="replace").replace("\r\n", "\n").strip()
        texts.setdefault(text, []).append(f"{name} {version}")
    if not files:
        without.append(f"{name} {version} ({licence})")
out = ["Ferrybox contains software and fonts by other people. Their notices and licences follow.", "Some parts are only in the version for one system. The Linux AppImage also carries GTK, WebKitGTK and other", "system libraries, most of them under the LGPL, unchanged and as separate files.", "", "Contents", ""]
out += [f"{n} {v}\n    {l}{'; ' + a if a else ''}{chr(10) + '    ' + r if r else ''}" for n, v, l, r, a, _ in parts]
out += ["", "These packages come without a licence file of their own. The licence they name is printed below with other packages:", "", *("    " + w for w in without)]
for text, who in texts.items():
    out += ["", "=" * 78, ", ".join(dict.fromkeys(who)), "=" * 78, "", text]
target, new = root / "THIRD-PARTY-NOTICES.txt", "\n".join(out) + "\n"
print(len(parts), "parts,", len(texts), "texts,", len(without), "without a file of their own")
print("copyleft or unusual:", sorted({l for _, _, l, *_ in parts if re.search("GPL|MPL|OFL|CDLA|see ", l)}))
bad = [f"{n} {v}: {l}" for n, v, l, *_ in parts if not fits(l)]
if bad:
    sys.exit("These licences are not on the list:\n" + "\n".join(bad))
if "--check" in sys.argv:
    if target.read_text(encoding="utf8") != new:
        sys.exit("THIRD-PARTY-NOTICES.txt is out of date. Run: python scripts/notices.py")
else:
    target.write_text(new, encoding="utf8", newline="\n")
