"""Fast local feedback. CI still tests the complete workspace."""
import argparse
import json
from pathlib import Path
import subprocess

root = Path(__file__).resolve().parents[1]
parser = argparse.ArgumentParser()
parser.add_argument("--base", default="HEAD")
parser.add_argument("--dry-run", action="store_true")
args = parser.parse_args()


def output(*cmd):
    return subprocess.check_output(cmd, cwd=root, text=True)


def run(*cmd):
    print("+", *cmd, flush=True)
    if not args.dry_run:
        subprocess.run(cmd, cwd=root, check=True)


files = set(output("git", "diff", "--name-only", "-z", args.base, "--").split("\0"))
files.update(output("git", "ls-files", "--others", "--exclude-standard", "-z").split("\0"))
files.discard("")
if not files:
    raise SystemExit("No changes relative to " + args.base)
packages = json.loads(output("cargo", "metadata", "--format-version", "1", "--no-deps"))["packages"]
selected = {p["name"] for p in packages if any(
    (root / file).is_relative_to(Path(p["manifest_path"]).parent) for file in files)}
shared = any(not f.startswith(("crates/", "apps/viewer/", "docs/")) and not f.endswith(".md") for f in files)
if shared or any(f.startswith("crates/") and not (root / f).exists() for f in files):
    selected = {p["name"] for p in packages}
while True:
    more = {p["name"] for p in packages if any(d["name"] in selected for d in p["dependencies"])}
    if more <= selected:
        break
    selected.update(more)
if selected:
    run("cargo", "test", "--locked", "--all-features", *(item for name in sorted(selected) for item in ("-p", name)))
if shared or "cad-desktop" in selected or any(f.startswith("apps/viewer/") for f in files):
    run("bash", "-c", "pnpm --dir apps/viewer test")
if "cad-cli" in selected or any(f.endswith(".md") for f in files):
    run("cargo", "build", "--locked", "-p", "cad-cli")
    target = Path(json.loads(output("cargo", "metadata", "--format-version", "1", "--no-deps"))["target_directory"])
    run("python3", "scripts/check-docs.py", str(target / "debug/cadc"))
