#!/usr/bin/env python3
"""Rassemble les licences des crates Rust liées dans Loba.
Usage, à la racine du code : python3 licences-rust.py [cible] > rust-crates-LICENSES.txt
À relancer après chaque changement de Cargo.lock."""
import json, pathlib, re, subprocess, sys

target = sys.argv[1] if len(sys.argv) > 1 else "x86_64-unknown-linux-gnu"
run = lambda *a: subprocess.run(a, check=True, capture_output=True, text=True).stdout
# « normal » : seulement ce qui est lié, sans les outils de compilation.
used = set()
for line in run("cargo", "tree", "--locked", "-e", "normal,no-proc-macro", "--target", target,
                "--prefix", "none", "--format", "{p}").splitlines():
    name, version = line.split()[:2]
    used.add((name, version.lstrip("v")))
meta = json.loads(run("cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target))
missing, texts = [], {}
for p in sorted(meta["packages"], key=lambda p: p["name"]):
    if (p["name"], p["version"]) not in used or p["name"] == "loba":
        continue
    root = pathlib.Path(p["manifest_path"]).parent
    label = f'{p["name"]} {p["version"]} ({p["license"] or p["license_file"]})'
    if p.get("authors"):
        label += " — " + ", ".join(re.sub(r"\s*<[^>]*>", "", a) for a in p["authors"])
    files = [f for f in sorted(root.iterdir())
             if f.is_file() and re.match(r"(licen[cs]e|copying|copyright|notice|unlicense)", f.name, re.I)]
    if not files:
        missing.append(label)
    for f in files:
        texts.setdefault(f.read_text(errors="replace").strip(), []).append(f"{label} [{f.name}]")
print("Licences des bibliothèques Rust de Loba\n")
for text, names in texts.items():
    print("=" * 78, *names, "-" * 78, text, "", sep="\n")
if missing:
    print("=" * 78, "Sans fichier de licence dans l'archive publiée (licence déclarée entre parenthèses) :", *missing, sep="\n")
