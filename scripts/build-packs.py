#!/usr/bin/env python3
"""Fetch pinned upstream steno dictionaries and build SQLite stock packs.

Uses the console's `pack` commands through a console-only example
(`plover-console --example pack`), not the GUI app: the GUI bundles
packs/*.db, so it can't be built before they exist (fresh clone or CI).
"""

import argparse
import json
import os
import shutil
import subprocess
import sys
import urllib.error
import urllib.request
from pathlib import Path


def repo_root() -> Path:
    return Path(__file__).resolve().parent.parent


def build_tool(root: Path) -> Path:
    exe = "pack.exe" if sys.platform == "win32" else "pack"
    print("Building the pack tool (console only, no GUI)...", flush=True)
    subprocess.run(
        [
            "cargo", "build", "--release",
            "--manifest-path", str(root / "app" / "Cargo.toml"),
            "-p", "plover-console", "--example", "pack",
        ],
        cwd=root,
        check=True,
    )
    tool = root / "app" / "target" / "release" / "examples" / exe
    if not tool.is_file():
        sys.exit(f"error: cargo build succeeded but the pack tool is not at {tool}")
    return tool


def fetch_file(url: str, dest: Path) -> int:
    req = urllib.request.Request(url, headers={"User-Agent": "Plover-life-pack-builder/1.0"})
    try:
        with urllib.request.urlopen(req, timeout=60) as resp:
            if resp.status != 200:
                sys.exit(f"error: HTTP {resp.status} fetching {url}")
            data = resp.read()
    except urllib.error.HTTPError as err:
        sys.exit(f"error: HTTP {err.code} fetching {url}: {err.reason}")
    except urllib.error.URLError as err:
        sys.exit(f"error: failed fetching {url}: {err.reason}")

    if not data:
        sys.exit(f"error: empty (0-byte) response from {url}")

    dest.parent.mkdir(parents=True, exist_ok=True)
    dest.write_bytes(data)
    return len(data)


def run_pack(tool: Path, root: Path, packs_dir: Path, userdata_dir: Path, args: list[str]) -> None:
    env = os.environ.copy()
    env["PLOVERRS_PACKS"] = str(packs_dir)
    # A throwaway userdata: never the developer's own settings, and never a
    # running app's (the console would send its commands there).
    env["PLOVERRS_USERDATA"] = str(userdata_dir)
    cmd = [str(tool), *args]
    res = subprocess.run(cmd, cwd=root, env=env, text=True, capture_output=True)
    if res.stdout.strip():
        print(res.stdout.strip())
    if res.stderr.strip():
        print(res.stderr.strip(), file=sys.stderr)
    if res.returncode != 0:
        sys.exit(f"error: command failed ({res.returncode}): {' '.join(cmd)}")


def clean_packs(packs_dir: Path) -> None:
    if not packs_dir.exists():
        return
    for pattern in ("*.db", "*.patch.json"):
        for path in packs_dir.glob(pattern):
            path.unlink()


def main() -> None:
    parser = argparse.ArgumentParser(description="Build stock dictionary SQLite packs from pinned upstream sources.")
    parser.add_argument("--clean", action="store_true", help="Remove existing packs/*.db and packs/*.patch.json before building.")
    parser.add_argument("--keep-tmp", action="store_true", help="Keep temporary downloaded files under tmp_dicts/.")
    args = parser.parse_args()

    root = repo_root()
    manifest_path = Path(__file__).resolve().parent / "packs-sources.json"
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    packs = manifest.get("packs", {})
    if not packs:
        sys.exit(f"error: no packs defined in {manifest_path}")

    tool = build_tool(root)
    packs_dir = root / "packs"
    tmp_root = root / "tmp_dicts"
    userdata_dir = tmp_root / "userdata"

    if args.clean:
        clean_packs(packs_dir)
    if tmp_root.exists():
        shutil.rmtree(tmp_root)

    try:
        packs_dir.mkdir(parents=True, exist_ok=True)
        userdata_dir.mkdir(parents=True, exist_ok=True)
        for pack_name, spec in packs.items():
            repo = spec["repo"]
            commit = spec["commit"]
            version = spec["version"]
            files = spec["files"]
            pack_tmp = tmp_root / pack_name
            pack_tmp.mkdir(parents=True, exist_ok=True)

            print(f"\n==> Fetching {pack_name} ({repo}@{commit[:7]}, {len(files)} file(s))", flush=True)
            for rel_path in files:
                url = f"https://raw.githubusercontent.com/{repo}/{commit}/{rel_path}"
                dest = pack_tmp / Path(rel_path).name
                size = fetch_file(url, dest)
                print(f"  fetched {dest.name} ({size:,} bytes)", flush=True)

            upstream = f"{repo}@{commit[:7]}"
            run_pack(tool, root, packs_dir, userdata_dir, ["pack", "build", pack_name, str(pack_tmp), version, upstream])

        print("\n==> Verifying packs", flush=True)
        run_pack(tool, root, packs_dir, userdata_dir, ["pack", "verify"])
    finally:
        if not args.keep_tmp and tmp_root.exists():
            shutil.rmtree(tmp_root, ignore_errors=True)


if __name__ == "__main__":
    main()
