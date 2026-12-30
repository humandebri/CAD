"""Report update opportunities without changing manifests or executing install scripts."""
import json
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
from urllib.request import Request, urlopen

# Some pnpm launchers are executable shell scripts without a shebang.
pnpm = ["bash", "-c", 'pnpm "$@"', "pnpm"]
root = Path(__file__).resolve().parents[1]
viewer = root / "apps/viewer"


def crates(path):
    request = Request("https://crates.io/api/v1/crates/" + path,
                      headers={"User-Agent": "cad-dependency-review (github.com/humandebri/CAD)"})
    with urlopen(request, timeout=30) as response:
        return json.load(response)


def review():
    version = crates("dxf")["crate"]["max_stable_version"]
    deps = crates(f"dxf/{version}/dependencies")["dependencies"]
    if any(dep["crate_id"] == "chrono" and dep["kind"] == "normal" for dep in deps):
        print(f"dxf {version} still uses chrono")
    else:
        print(f"::warning::Review released dxf {version} and verify DXF compatibility before switching")

    config = (viewer / "pnpm-workspace.yaml").read_text()
    rules = re.findall(r"^  '[^']+@[^']+': .+$", config, re.M)
    for rule in rules:
        with tempfile.TemporaryDirectory() as directory:
            for name in ["package.json", "pnpm-lock.yaml"]:
                shutil.copyfile(viewer / name, Path(directory) / name)
            (Path(directory) / "pnpm-workspace.yaml").write_text(config.replace(rule + "\n", ""))
            subprocess.run([*pnpm, "install", "--lockfile-only", "--no-frozen-lockfile", "--ignore-scripts"],
                           cwd=directory, stdout=subprocess.DEVNULL, check=True, timeout=120)
            audit = subprocess.run([*pnpm, "audit", "--json"], cwd=directory,
                                   capture_output=True, text=True, timeout=90)
            data = json.loads(audit.stdout)
            if "error" in data or audit.returncode not in (0, 1):
                raise RuntimeError(audit.stdout + audit.stderr)
            if audit.returncode == 0:
                print(f"::warning::Candidate for removal after desktop tests: {rule.strip()}")
            elif data.get("advisories") or data.get("vulnerabilities"):
                print(f"Keep {rule.strip()}: vulnerabilities detected without it")
            else:
                raise RuntimeError(audit.stdout + audit.stderr)


if __name__ == "__main__":
    review()
