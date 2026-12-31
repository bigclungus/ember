#!/usr/bin/env python3
"""Create the host key map and one local-tunnel profile per person, without displaying tokens."""
import argparse
import json
import os
from pathlib import Path
import re
import secrets


def provision(folder, names):
    if not names or any(not re.fullmatch(r'[A-Za-z0-9_-]{1,48}', name) for name in names):
        raise ValueError("Choose names of 1–48 letters, digits, underscores or hyphens")
    if len({name.lower() for name in names}) != len(names):
        raise ValueError("Choose distinct names")
    folder.mkdir(mode=0o700, parents=True, exist_ok=False)

    def write(path, values):
        with os.fdopen(os.open(path, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600), "w") as f:
            json.dump(values, f)
            f.write("\n")

    keys = {name: secrets.token_urlsafe(32) for name in names}
    write(folder / "keys.json", keys)
    for name, token in keys.items():
        write(folder / f"{name}.lab.json", {"url": "http://127.0.0.1:9173", "token": token})


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("folder", type=Path, help="new private directory outside your workspace")
    p.add_argument("names", nargs="+")
    options = p.parse_args()
    try:
        provision(options.folder, options.names)
    except (ValueError, OSError) as exc:
        p.error(str(exc))
