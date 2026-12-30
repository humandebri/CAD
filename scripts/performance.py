"""Measure released CAD binaries on reproducible line grids on macOS/Linux."""
import argparse
import json
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]


def fixture(directory, count):
    source = ROOT / "examples/house-small"
    drawing = Path("drawings/plan_1f")
    for relative in [Path("cad.project.toml"), drawing / "layouts.toml", *[p.relative_to(source) for p in (source / "rules").glob("*.toml")]]:
        target = directory / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source / relative, target)
    with (directory / drawing / "entities.ndjson").open("w") as out:
        for i in range(count):
            x, y = i % 400 * 80, i // 400 * 80
            print(json.dumps(dict(schema_version="0.3", id=f"ent_{i+1:026d}", type="line",
                                  layer="0-1", p1=[x, y], p2=[x + 40, y + 40])), file=out)


def sample(binary, directory):
    with tempfile.TemporaryFile() as output:
        with subprocess.Popen([binary, directory], stdout=output) as child:
            _, status, usage = os.wait4(child.pid, 0)
            child.returncode = os.waitstatus_to_exitcode(status)
            if child.returncode:
                raise SystemExit(f"benchmark exited with {child.returncode}")
        output.seek(0)
        metrics = json.load(output)
    metrics["peak_mib"] = usage.ru_maxrss / (1024**2 if sys.platform == "darwin" else 1024)
    return metrics


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--baseline", type=Path, help="previous JSON from comparable hardware")
    args = parser.parse_args()
    subprocess.run(["cargo", "build", "--locked", "--release", "-p", "cad-cli", "--bin", "cadc",
                    "--example", "cad_perf"], cwd=ROOT, check=True)
    release = Path(json.loads(subprocess.check_output(
        ["cargo", "metadata", "--no-deps", "--format-version", "1"], cwd=ROOT))["target_directory"]) / "release"
    results = {}
    for size in (10000, 100000):
        with tempfile.TemporaryDirectory() as d:
            fixture(Path(d), size)
            subprocess.run([release / "cadc", "check", d, "--target", "cad", "--format", "json", "--out", "-"],
                           stdout=sys.stderr, check=True)
            samples = [sample(release / "examples/cad_perf", d) for _ in range(3)]
            results[str(size)] = {k: round(statistics.median(s[k] for s in samples), 3) for k in samples[0]}
    print(json.dumps(results, indent=2))
    limits = {"load_ms": 5000, "index_ms": 5000, "snap_us": 100, "pdf_ms": 15000, "peak_mib": 2048}
    baseline = json.loads(args.baseline.read_text()) if args.baseline else None
    errors = []
    for size, row in results.items():
        for key, value in row.items():
            limit = limits[key]
            if size == "100000":
                ratio = 8 if key == "snap_us" else 25
                limit = min(limit, results["10000"][key] * ratio)
            if baseline:
                limit = min(limit, baseline[size][key] * 1.5)
            if value > limit:
                errors.append(f"{size} {key}: {value} > {limit:.3f}")
    if errors:
        raise SystemExit("\n".join(errors))


if __name__ == "__main__":
    main()
