import { useState } from "preact/hooks";
import { FilePlus2, FileOutput } from "lucide-preact";
import { type ExportReport } from "./artifacts";

export function ProjectSetupDialog(props: {
  mode: ProjectSetupMode;
  busy: boolean;
  drawingNames: string[];
  onCancel: () => void;
  onChooseParent: () => Promise<string | null>;
  onSubmit: (values: {
    parentDir: string;
    folderName: string;
    projectName: string;
    drawing: string;
    paper: string;
    orientation: "landscape" | "portrait";
    scaleDenominator: number;
    sourceDrawing: string;
  }) => void | Promise<void>;
}) {
  const { mode, busy, drawingNames, onCancel, onChooseParent, onSubmit } = props;
  const [parentDir, setParentDir] = useState("");
  const [folderName, setFolderName] = useState("my-cad-project");
  const [projectName, setProjectName] = useState("My CAD Project");
  const [drawing, setDrawing] = useState(mode === "new" ? "plan" : "new-drawing");
  const [paper, setPaper] = useState("A3");
  const [orientation, setOrientation] = useState<"landscape" | "portrait">("landscape");
  const [scaleDenominator, setScaleDenominator] = useState(100);
  const [sourceDrawing, setSourceDrawing] = useState(drawingNames[0] ?? "");
  const title = mode === "new" ? "New Project" : mode === "add" ? "Add Drawing" : "Duplicate Drawing";
  const valid = drawing.trim() !== ""
    && (mode !== "new" || (parentDir !== "" && folderName.trim() !== "" && projectName.trim() !== ""))
    && (mode !== "duplicate" || sourceDrawing !== "");

  return (
    <div class="dialog-backdrop" role="presentation">
      <section class="export-dialog project-setup-dialog" role="dialog" aria-modal="true" aria-labelledby="project-setup-title">
        <header>
          <div>
            <p class="eyebrow">Canonical CAD source</p>
            <h2 id="project-setup-title">{title}</h2>
          </div>
          <button type="button" class="tool-button" disabled={busy} onClick={onCancel}>Close</button>
        </header>
        {mode === "new" && (
          <>
            <label class="field-label">
              Parent folder
              <span class="folder-picker-row">
                <input value={parentDir} readOnly placeholder="Choose a folder" />
                <button type="button" class="tool-button" disabled={busy} onClick={() => void onChooseParent().then((path) => path !== null && setParentDir(path))}>Choose</button>
              </span>
            </label>
            <label class="field-label">Project folder<input value={folderName} onInput={(event) => setFolderName(event.currentTarget.value)} /></label>
            <label class="field-label">Project name<input value={projectName} onInput={(event) => setProjectName(event.currentTarget.value)} /></label>
          </>
        )}
        {mode === "duplicate" && (
          <label class="field-label">Source drawing<select value={sourceDrawing} onChange={(event) => setSourceDrawing(event.currentTarget.value)}>{drawingNames.map((name) => <option value={name} key={name}>{name}</option>)}</select></label>
        )}
        <label class="field-label">New drawing name<input value={drawing} onInput={(event) => setDrawing(event.currentTarget.value)} /></label>
        {mode !== "duplicate" && (
          <div class="template-grid">
            <label class="field-label">Paper<select value={paper} onChange={(event) => setPaper(event.currentTarget.value)}><option>A3</option><option>A4</option></select></label>
            <label class="field-label">Orientation<select value={orientation} onChange={(event) => setOrientation(event.currentTarget.value as "landscape" | "portrait")}><option value="landscape">Landscape</option><option value="portrait">Portrait</option></select></label>
            <label class="field-label">Scale<select value={scaleDenominator} onChange={(event) => setScaleDenominator(Number(event.currentTarget.value))}>{[20, 50, 100, 200].map((value) => <option value={value} key={value}>1:{value}</option>)}</select></label>
          </div>
        )}
        <footer>
          <button type="button" class="tool-button primary" disabled={busy || !valid} onClick={() => void onSubmit({ parentDir, folderName, projectName, drawing, paper, orientation, scaleDenominator, sourceDrawing })}>
            <FilePlus2 size={16} aria-hidden="true" />
            {busy ? "Working" : title}
          </button>
        </footer>
      </section>
    </div>
  );
}

export function ExportJwwDialog(props: {
  drawingNames: string[];
  busy: boolean;
  report: ExportReport | null;
  onCancel: () => void;
  onExport: (drawing: string, allowLossy: boolean) => void | Promise<void>;
}) {
  const { drawingNames, busy, report, onCancel, onExport } = props;
  const [drawing, setDrawing] = useState(drawingNames[0] ?? "");
  const [allowLossy, setAllowLossy] = useState(false);
  return (
    <div class="dialog-backdrop" role="presentation">
      <section class="export-dialog" role="dialog" aria-modal="true" aria-labelledby="export-title">
        <header>
          <div>
            <p class="eyebrow">Experimental</p>
            <h2 id="export-title">Export JWW</h2>
          </div>
          <button type="button" class="tool-button" disabled={busy} onClick={onCancel}>Close</button>
        </header>
        <label class="field-label">
          Drawing
          <select value={drawing} onChange={(event) => setDrawing(event.currentTarget.value)}>
            {drawingNames.map((name) => <option value={name} key={name}>{name}</option>)}
          </select>
        </label>
        <label class="checkbox-row">
          <input type="checkbox" checked={allowLossy} onChange={(event) => setAllowLossy(event.currentTarget.checked)} />
          Allow lossy export
        </label>
        {report?.status === "blocked" && (
          <div class="export-issues">
            <strong>{report.blockers.length} blocker(s)</strong>
            {report.blockers.map((issue, index) => (
              <p key={`${issue.code}-${index}`}><code>{issue.code}</code> {issue.message}</p>
            ))}
          </div>
        )}
        <footer>
          <button
            type="button"
            class="tool-button primary"
            disabled={busy || drawing === ""}
            onClick={() => void onExport(drawing, allowLossy)}
          >
            <FileOutput size={16} aria-hidden="true" />
            {busy ? "Exporting" : "Choose Destination"}
          </button>
        </footer>
      </section>
    </div>
  );
}

export type ProjectSetupMode = "new" | "add" | "duplicate";
