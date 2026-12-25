#!/usr/bin/env python3
"""Prints the licence texts of every crate linked into one or more packages.

usage: scripts/third-party-licenses.py PACKAGE... TARGET > THIRD-PARTY-LICENSES.txt

The texts come from the sources Cargo built, so they always match the lock file.
"""
import json
import re
import subprocess
import sys
from pathlib import Path

LICENCE_FILE = re.compile(r"^(licen[cs]e|copying|notice|copyright|unlicense)", re.IGNORECASE)
RULE = "=" * 80


def cargo(*arguments):
    return subprocess.run(["cargo", *arguments], check=True, stdout=subprocess.PIPE, encoding="utf-8").stdout


def linked_crates(packages, target):
    """(name, version) of the packages' normal dependencies, without this workspace's own crates."""
    chosen = [argument for package in packages for argument in ("-p", package)]
    lines = cargo("tree", "--locked", *chosen, "-e", "normal", "--target", target,
                  "--prefix", "none", "-f", "{p}").splitlines()
    found = {tuple(line.split()[:2]) for line in lines if line.strip()}
    return {(name, version.removeprefix("v")) for name, version in found}


def licence_files(folder, declared):
    files = [path for path in folder.iterdir() if path.is_file() and LICENCE_FILE.match(path.name)]
    if declared and (folder / declared).is_file():
        files.append(folder / declared)
    return sorted(set(path.resolve() for path in files))


def describe(crate):
    holders = ", ".join(re.sub(r"\s*<[^>]*>?", "", author) for author in crate["authors"])
    return "\n".join([
        f"{crate['name']} {crate['version']}",
        f"Licence: {crate['license'] or 'see the text below'}",
        *([f"Authors: {holders}"] if holders else []),
        f"Source: {crate['repository'] or 'https://crates.io/crates/' + crate['name']}",
    ])


def main(packages, target):
    names = " and ".join(packages)
    wanted = linked_crates(packages, target)
    metadata = json.loads(cargo("metadata", "--locked", "--format-version", "1", "--filter-platform", target))
    own = set(metadata["workspace_members"])
    crates = sorted((c for c in metadata["packages"]
                     if (c["name"], c["version"]) in wanted and c["id"] not in own),
                    key=lambda c: (c["name"], c["version"]))
    if not crates:
        sys.exit(f"no dependencies found for {names}")

    # The same text is printed once, below all crates that carry it.
    by_text, bare = {}, []
    for crate in crates:
        folder = Path(crate["manifest_path"]).parent
        files = licence_files(folder, crate["license_file"])
        if not files:
            bare.append(crate)
        for path in files:
            text = path.read_text(encoding="utf-8", errors="replace").strip()
            by_text.setdefault(text, []).append(crate)

    print(f"Third-party crates in {names} ({target}): {len(crates)}\n")
    if bare:
        print("These packages contain no licence file. Their licence is the one declared here. The MIT")
        print("and Apache-2.0 texts are printed below with other crates.\n")
        print("\n\n".join(describe(crate) for crate in bare))
        print()
    for text, users in by_text.items():
        print(RULE)
        print("\n\n".join(describe(crate) for crate in users))
        print(f"{RULE}\n\n{text}\n")


if __name__ == "__main__":
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8", newline="\n")
    main(sys.argv[1:-1], sys.argv[-1])
