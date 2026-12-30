import { cpSync, mkdirSync, mkdtempSync, rmSync, appendFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { resolve } from "node:path";
import { spawnSync } from "node:child_process";

const viewerRoot = resolve(import.meta.dirname, "..");
const workspaceRoot = resolve(viewerRoot, "../..");
const targetDir = resolve(workspaceRoot, process.env.CARGO_TARGET_DIR || "target");
const runRoot = mkdtempSync(resolve(tmpdir(), "cad-desktop-e2e-"));
const projectPath = resolve(runRoot, "project");
const pdfPath = resolve(runRoot, "desktop-smoke.pdf");
cpSync(resolve(workspaceRoot, "examples/house-small"), projectPath, { recursive: true });

const env = {
  ...process.env,
  VITE_CAD_DESKTOP_E2E: "1",
  VITE_CAD_E2E_PROJECT_PATH: projectPath,
  VITE_CAD_E2E_PDF_PATH: pdfPath,
  CAD_E2E_PROJECT_PATH: projectPath,
  CAD_E2E_PDF_PATH: pdfPath,
  CARGO_TARGET_DIR: targetDir,
  CAD_E2E_CLI: resolve(targetDir, "debug/cadc"),
  CAD_E2E_BINARY_PATH: resolve(targetDir, "debug/cad-desktop"),
};

function run(command, args) {
  const result = spawnSync(command, args, { cwd: viewerRoot, env, stdio: "inherit" });
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error(`${command} exited with ${result.status ?? 1}`);
}

let succeeded = false;
try {
  run(resolve(viewerRoot, "node_modules/.bin/tauri"), ["build", "--debug", "--no-bundle", "--features", "desktop-e2e", "--config", "src-tauri/tauri.e2e.conf.json"]);
  run("cargo", ["build", "--locked", "-p", "cad-cli", "--bin", "cadc"]);
  for (const scenario of ["edits, comments, and observes", "persists a dimensioned room"]) {
    rmSync(projectPath, { recursive: true, force: true });
    cpSync(resolve(workspaceRoot, "examples/house-small"), projectPath, { recursive: true });
    appendFileSync(resolve(projectPath, "rules/styles.toml"), '\n[text_styles.title]\nfont_family = "Hiragino Sans"\nheight = 350\nwidth = 175\nspacing = 0\nalign = "left"\n');
    appendFileSync(resolve(projectPath, "rules/styles.toml"), '\n[pens.picked_outline]\ncolor="jw_black"\nline_type="solid"\nline_width=0.4\n');
    run(env.CAD_E2E_CLI, ["check", projectPath, "--target", "cad", "--format", "json", "--out", "-"]);
    for (const args of [["init"], ["config", "user.name", "CAD desktop test"], ["config", "user.email", "cad@example.invalid"], ["add", "."], ["commit", "-m", "baseline"]]) {
      run("git", ["-C", projectPath, ...args]);
    }
    rmSync(pdfPath, { force: true });
    run(resolve(viewerRoot, "node_modules/.bin/wdio"), ["run", "wdio.desktop.conf.mjs", "--mochaOpts.grep", scenario]);
  }
  succeeded = true;
} finally {
  if (!succeeded) {
    const artifactRoot = resolve(viewerRoot, "test-results/desktop-e2e");
    rmSync(artifactRoot, { recursive: true, force: true });
    mkdirSync(artifactRoot, { recursive: true });
    cpSync(runRoot, artifactRoot, { recursive: true });
  }
  if (process.env.CAD_E2E_KEEP_ARTIFACTS === "1") {
    process.stderr.write(`desktop E2E artifacts: ${runRoot}\n`);
  } else {
    rmSync(runRoot, { recursive: true, force: true });
  }
}
