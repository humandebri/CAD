import type { DrawingHistoryRequest, DrawingEditResult } from "./artifacts";
import { undoDrawingEdit, redoDrawingEdit, shouldRefreshDesktopReview } from "./desktop-editor";
import { formatError } from "./app-errors";

export type HistoryTarget = { project: string; drawing: string; sequence: number };

export function historyDisposition(request: HistoryTarget, current: HistoryTarget | null) {
  if (!current || request.project !== current.project || request.drawing !== current.drawing) return "ignore";
  // A watcher may have loaded a snapshot before the edit finished publishing.
  return request.sequence === current.sequence ? "apply" : "refresh";
}

export async function changeHistory(
  undo: boolean,
  target: HistoryTarget,
  files: DrawingHistoryRequest["expected_files"],
  current: () => HistoryTarget | null,
  refresh: (path: string) => void,
  message: (text: string) => void,
): Promise<DrawingEditResult | null> {
  const execute = undo ? undoDrawingEdit : redoDrawingEdit;
  try {
    const result = await execute(target.project, { drawing: target.drawing, expected_files: files });
    const action = historyDisposition(target, current());
    if (action === "refresh") refresh(target.project);
    return action === "apply" ? result : null;
  } catch (error) {
    const action = historyDisposition(target, current());
    if (action === "ignore") return null;
    const text = formatError(error, undo ? "undo failed" : "redo failed");
    if (action === "apply") message(text);
    if (action === "refresh" || shouldRefreshDesktopReview(text)) refresh(target.project);
    return null;
  }
}
