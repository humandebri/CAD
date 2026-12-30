"""Check documented contracts and generate usage from the default-feature binary."""
import argparse
from pathlib import Path
import re
import subprocess

root = Path(__file__).resolve().parents[1]
parser = argparse.ArgumentParser()
parser.add_argument("cadc", type=Path)
parser.add_argument("--write", action="store_true")
args = parser.parse_args()


def help_text(*command):
    return subprocess.check_output([args.cadc.resolve(), *command, "--help"], text=True)


def compare(label, expected, actual):
    if expected != actual:
        raise SystemExit(f"{label}: missing {sorted(expected-actual)}, stale {sorted(actual-expected)}")


commands = re.findall(r"^  ([a-z][-a-z]+) +", help_text(), re.M)
commands.remove("help")
cli = (root / "docs/cli.md").read_text()
listed = re.findall(r"^\| `([-a-z]+)` \|", cli, re.M)
compare("CLI", set(commands), set(listed))
if len(listed) != len(commands):
    raise SystemExit("Duplicate CLI rows")

source = (root / "crates/cad-check/src/lib.rs").read_text().split("#[cfg(test)]")[0]
codes = set(re.findall(r'"([a-z_]+\.[a-z0-9_]+)"', source))
diagnostics = (root / "docs/diagnostics.md").read_text()
compare("diagnostics", codes, set(re.findall(r"^\s*- `([a-z_]+\.[a-z0-9_]+)`", diagnostics, re.M)))
for file in ["README.md", "docs/README.md", "docs/cli.md", "docs/diagnostics.md", "docs/maintenance.md"]:
    text = (root / file).read_text()
    for line in text.splitlines():
        for number, unit in re.findall(r"全 (\d+) (サブコマンド|コマンド|コード|種)", line):
            expected = len(codes) if unit == "コード" or (unit == "種" and "診断" in line) else len(commands)
            if int(number) != expected:
                raise SystemExit(f"{file}: expected {expected} {unit}")
    for link in re.findall(r'\]\(([^)#]+)', text):
        if ":" not in link and not (root / file).parent.joinpath(link).exists():
            raise SystemExit(f"{file}: broken link {link}")

lines = ["# cadc の引数一覧", "", "<!-- scripts/check-docs.py --write で生成。直接編集しないでください。 -->",
         "", "各コマンドの用途は [CLI リファレンス](cli.md) を参照してください。", ""]
for command in sorted(commands):
    help_output = help_text(command)
    usage = next(line.removeprefix("Usage: ") for line in help_output.splitlines() if line.startswith("Usage: "))
    options = sorted(set(re.findall(r"^\s+(?:-\w, )?(--[\w-]+)", help_output, re.M)) - {"--help"})
    lines.extend([f"## {command}", "", f"`{usage}`", ""])
    if options:
        lines.extend(["、".join(f"`{option}`" for option in options), ""])
path = root / "docs/cli-usage.md"
content = "\n".join(lines)
if args.write:
    path.write_text(content)
elif not path.exists() or content != path.read_text():
    raise SystemExit("Run scripts/check-docs.py <cadc> --write and review the changes")
print(f"Checked {len(commands)} commands, {len(codes)} diagnostics and documentation links")
