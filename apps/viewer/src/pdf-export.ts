import { confirm, save } from "@tauri-apps/plugin-dialog";
import type { PdfExportRequest } from "./artifacts";
import { exportDrawingPdfFromDesktop, type PdfExportGuard } from "./desktop-layers";
import { formatError } from "./app-errors";
import { shouldRefreshDesktopReview } from "./desktop-editor";

export async function exportActivePdf(
  request: Omit<PdfExportRequest, "outputPath" | "overwrite">,
  projectName: string,
  guard: PdfExportGuard,
  setBusy: (busy: boolean) => void,
  showMessage: (message: string) => void,
  refresh: (path: string) => void,
) {
  const sequence = guard.begin();
  const current = () => guard.accepts(sequence);
  setBusy(true);
  try {
    const outputPath = import.meta.env.VITE_CAD_DESKTOP_E2E === "1"
      ? import.meta.env.VITE_CAD_E2E_PDF_PATH
      : await save({
          title: "Export PDF",
          defaultPath: `${projectName}-${request.drawing}.pdf`,
          filters: [{ name: "PDF", extensions: ["pdf"] }],
        });
    if (typeof outputPath !== "string" || !current()) return;
    try {
      await exportDrawingPdfFromDesktop({ ...request, outputPath, overwrite: false });
    } catch (error) {
      if (!current()) return;
      if (!formatError(error, "").includes("output already exists")) throw error;
      const approved = await confirm("Replace the existing PDF file?", { title: "Export PDF", kind: "warning" });
      if (!approved || !current()) return;
      await exportDrawingPdfFromDesktop({ ...request, outputPath, overwrite: true });
    }
    if (current()) showMessage("PDF exported from the active layout");
  } catch (error) {
    if (!current()) return;
    const message = formatError(error, "PDF export failed");
    showMessage(message);
    if (shouldRefreshDesktopReview(message)) refresh(request.projectPath);
  } finally {
    setBusy(false);
  }
}
