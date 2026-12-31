"""Render one IDE changelog section and the versions from this release's checkout."""

from pathlib import Path
import sys
import tomllib


IDE = Path(__file__).resolve().parents[1]


def read_toml(path):
    with path.open("rb") as source:
        return tomllib.load(source)


def changes(version):
    text = (IDE / "CHANGELOG.md").read_text(encoding="utf-8")
    sections = [s.partition("\n") for s in ("\n" + text).split("\n## ")[1:]]
    matches = [body.strip() for heading, _, body in sections if heading == version]
    if len(matches) != 1 or not matches[0]:
        sys.exit(f"Expected one nonempty section for {version} in ide/CHANGELOG.md")
    for line in matches[0].splitlines():
        if not line.startswith("- ") or not line[2:].strip():
            sys.exit("Write each change on its own line beginning with '- '")
    return matches[0]


def versions():
    packages = read_toml(IDE / "Cargo.lock")["package"]
    for label, name in [
        ("Ember IDE", "ember-ide"),
        ("Latch RTL", "ember-latch"),
        ("CPU", "ember-cpu"),
        ("Assembler (ASM)", "ember-asm"),
        ("Compiler", "ember-compiler"),
        ("GPUI", "gpui"),
        ("Oxc (TypeScript transpiler)", "oxc"),
        ("rquickjs (QuickJS bindings)", "rquickjs"),
        ("Pi agent", "pi-agent"),
    ]:
        found = [p["version"] for p in packages if p["name"] == name]
        if len(found) != 1:
            sys.exit(f"Expected one version of {name} in ide/Cargo.lock")
        yield label, found[0]
    web = read_toml(IDE.parent / "web/Cargo.toml")["package"]
    yield "WebAssembly (separate build)", web["version"]


if __name__ == "__main__":
    version = read_toml(IDE / "Cargo.toml")["package"]["version"]
    rows = dict(versions())
    if sys.argv[1:] != [version] or rows["Ember IDE"] != version:
        sys.exit("IDE release version must match ide/Cargo.toml and ide/Cargo.lock")
    print("## Changes\n", changes(version), sep="\n")
    print("\n## Component versions\n")
    print("| Component | Version |")
    print("| --- | --- |")
    for label, number in rows.items():
        print(f"| {label} | {number} |")
