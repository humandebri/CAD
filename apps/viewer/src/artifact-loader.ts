import {
  type Artifacts,
  type CheckDiagnostic,
  type CheckReport,
  type CommentRecord,
  type DiffChange,
  type DiffReport,
  type DiffWarning,
} from "./artifacts";

import { sanitizeSvg } from "./svg-sanitizer";
import { layerWorkspaceFromSvg } from "./layer-workspace";
const paths = {
  sheetSvg: "/build/plan_1f.svg",
  diffSvg: "/build/plan_1f.diff.svg",
  check: "/build/check.json",
  diff: "/build/diff.json",
  comments: "/comments/plan_1f.ndjson",
};

export async function loadArtifacts(): Promise<Artifacts> {
  const [sheetSvg, diffSvg, checkValue, diffValue, commentsText] = await Promise.all([
    fetchText(paths.sheetSvg),
    fetchText(paths.diffSvg),
    fetchJson(paths.check),
    fetchJson(paths.diff),
    fetchText(paths.comments),
  ]);
  const safeSheetSvg = sanitizeSvg(sheetSvg);
  return {
    sheetSvg: safeSheetSvg,
    diffSvg: sanitizeSvg(diffSvg),
    check: parseCheckReport(checkValue),
    diff: parseDiffReport(diffValue),
    comments: parseComments(commentsText),
    commentsRevision: "",
    layers: layerWorkspaceFromSvg(safeSheetSvg),
    drawingNames: ["plan_1f"],
    currentDrawing: "plan_1f",
    editor: {
      drawing: "plan_1f",
      revision: "web",
      entities: [],
      text_styles: [],
      dimension_styles: [],
      pens: [],
      fills: [],
    },
    blocks: [],
    layouts: [],
  };
}

async function fetchText(path: string): Promise<string> {
  const response = await fetch(path);
  if (!response.ok) {
    throw new Error(`${path} returned ${response.status}`);
  }
  return response.text();
}

async function fetchJson(path: string): Promise<unknown> {
  const response = await fetch(path);
  if (!response.ok) {
    throw new Error(`${path} returned ${response.status}`);
  }
  return response.json();
}

function parseCheckReport(value: unknown): CheckReport {
  if (!isRecord(value)) {
    throw new Error("check.json is not an object");
  }
  return {
    schema_version: readString(value.schema_version),
    status: readString(value.status),
    diagnostics: readArray(value.diagnostics).map(parseCheckDiagnostic),
  };
}

function parseCheckDiagnostic(value: unknown): CheckDiagnostic {
  if (!isRecord(value)) {
    throw new Error("diagnostic is not an object");
  }
  return {
    code: readString(value.code),
    message: readString(value.message),
    severity: readString(value.severity),
    file: readOptionalString(value.file),
    line: readOptionalNumber(value.line),
    entity_id: readOptionalString(value.entity_id),
    field: readOptionalString(value.field),
  };
}

function parseDiffReport(value: unknown): DiffReport {
  if (!isRecord(value)) {
    throw new Error("diff.json is not an object");
  }
  return {
    schema_version: readString(value.schema_version),
    status: readString(value.status),
    changes: readArray(value.changes).map(parseDiffChange),
    warnings: readArray(value.warnings).map(parseDiffWarning),
    configuration_changes: Array.isArray(value.configuration_changes)
      ? value.configuration_changes.map((change) => {
        if (!isRecord(change)) throw new Error("configuration change is not an object");
        return {
          path: readString(change.path),
          kind: readString(change.kind) as "added" | "removed" | "modified",
          before: change.before,
          after: change.after,
        };
      })
      : [],
  };
}

function parseDiffChange(value: unknown): DiffChange {
  if (!isRecord(value)) {
    throw new Error("diff change is not an object");
  }
  return {
    entity_id: readString(value.entity_id),
    drawing: readString(value.drawing),
    kind: readString(value.kind),
    reasons: readArray(value.reasons).map(readString),
  };
}

function parseDiffWarning(value: unknown): DiffWarning {
  if (!isRecord(value)) {
    throw new Error("diff warning is not an object");
  }
  return {
    kind: readString(value.kind),
    entity_ids: readArray(value.entity_ids).map(readString),
    drawing: readString(value.drawing),
    message: readString(value.message),
  };
}

function parseComments(text: string): CommentRecord[] {
  return text
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line.length > 0)
    .map((line) => parseComment(JSON.parse(line)));
}

function parseComment(value: unknown): CommentRecord {
  if (!isRecord(value)) {
    throw new Error("comment is not an object");
  }
  return {
    id: readString(value.id),
    drawing: readString(value.drawing),
    entity_ids: readArray(value.entity_ids).map(readString),
    text: readString(value.text),
    status: readString(value.status),
    binding_state: isRecord(value.binding) ? 'invalid' : 'unbound',
  };
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function readArray(value: unknown): unknown[] {
  if (!Array.isArray(value)) {
    return [];
  }
  return value;
}

function readString(value: unknown): string {
  if (typeof value !== "string") {
    return "";
  }
  return value;
}

function readOptionalString(value: unknown): string | undefined {
  return typeof value === "string" ? value : undefined;
}

function readOptionalNumber(value: unknown): number | undefined {
  return typeof value === "number" ? value : undefined;
}
