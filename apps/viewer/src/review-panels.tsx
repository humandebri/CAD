import { AlertTriangle, CheckCircle2, FileJson2, Plus, RefreshCw } from "lucide-preact";
import {
  type Artifacts,
  type AiContextState,
  type CheckDiagnostic,
  type CommentRecord,
  type DiffChange,
  type LiveReviewState,
  type ProjectState,
} from "./artifacts";

export type LoadState = "idle" | "loading" | "ready" | "error";

export function PanelHeader(props: {
  artifacts: Artifacts | null;
  importMessage: string;
  liveReviewState: LiveReviewState;
  loadState: LoadState;
  projectState: ProjectState | null;
}) {
  const { artifacts, importMessage, liveReviewState, loadState, projectState } = props;
  const status = artifacts === null ? loadState : `${artifacts.check.status} / ${artifacts.diff.status}`;
  return (
    <div class="panel-header">
      <div>
        <p class="eyebrow">Project navigator</p>
        <h1>{projectState?.project_name ?? artifacts?.currentDrawing ?? "CAD workspace"}</h1>
        {projectState !== null && <p class="project-path">{projectState.project_path}</p>}
        {importMessage !== "" && <p class="warning-line">{importMessage}</p>}
        {projectState?.jww_edit_capability === "mapped_v600" && (
          <p class="success-line">JWW v600 record mapping verified; compatible edits can be saved</p>
        )}
        {projectState?.jww_compatibility_state === "editable_lossless"
          && projectState.jww_edit_capability !== "mapped_v600" && (
          <p class="warning-line">JWW original verified; this import is exact-extraction only</p>
        )}
        {projectState?.jww_compatibility_state != null
          && projectState.jww_compatibility_state !== "editable_lossless" && (
          <p class="warning-line">
            JWW preserved read-only: {projectState.jww_compatibility_reason ?? "unsupported compatibility state"}
          </p>
        )}
        {liveReviewState.status === "error" && (
          <p class="warning-line">Live review: {liveReviewState.message ?? "unknown error"}</p>
        )}
      </div>
      <span class="status-chip">{status}</span>
    </div>
  );
}

export function AiContextStatusLine(props: { state: AiContextState }) {
  const { state } = props;
  if (state.status === "ready") {
    return (
      <p class="success-line" title={state.markdown_path ?? undefined}>
        <CheckCircle2 size={16} aria-hidden="true" />
        AI Context: ready
      </p>
    );
  }
  if (state.status === "error") {
    return <p class="warning-line">AI Context: write failed: {state.message ?? "unknown error"}</p>;
  }
  return <p class="context-idle">AI Context: no entity selected</p>;
}

export function LiveReviewStatus(props: { state: LiveReviewState }) {
  const { state } = props;
  const label = `Live: ${state.status}`;
  const icon =
    state.status === "watching" ? (
      <CheckCircle2 size={15} aria-hidden="true" />
    ) : state.status === "error" ? (
      <AlertTriangle size={15} aria-hidden="true" />
    ) : (
      <RefreshCw
        size={15}
        class={state.status === "refreshing" ? "is-spinning" : undefined}
        aria-hidden="true"
      />
    );
  return (
    <span
      class={`live-review-status is-${state.status}`}
      title={state.message}
      aria-live="polite"
    >
      {icon}
      {label}
    </span>
  );
}

export function ResultPanel(props: {
  artifacts: Artifacts;
  selectedEntityId: string;
  onSelectEntity: (entityId: string, focus: boolean) => void;
  canEditComments: boolean;
  onCreateComment: () => void;
  onToggleCommentStatus: (comment: CommentRecord) => void;
}) {
  const {
    artifacts,
    selectedEntityId,
    onSelectEntity,
    canEditComments,
    onCreateComment,
    onToggleCommentStatus,
  } = props;
  return (
    <div class="result-stack">
      <section class="result-section">
        <h2>
          <FileJson2 size={17} aria-hidden="true" />
          Diff
        </h2>
        {artifacts.comparison !== undefined && <p class="row-note snapshot-identity">
          {artifacts.comparison.base.revision} ({artifacts.comparison.base.snapshot_blake3.slice(0, 8)})
          {" → "}{artifacts.comparison.head.revision} ({artifacts.comparison.head.snapshot_blake3.slice(0, 8)})
        </p>}
        {artifacts.diffUnavailable !== undefined && (
          <p class="warning-line">{artifacts.diffUnavailable}</p>
        )}
        <div class="result-list">
          {artifacts.diff.changes.map((change) => (
            <button
              type="button"
              class={
                selectedEntityId === change.entity_id
                  ? `result-row ${change.kind} is-selected`
                  : `result-row ${change.kind}`
              }
              key={change.entity_id}
              onClick={() => onSelectEntity(change.entity_id, true)}
            >
              <span class="row-kind">{change.kind}</span>
              <span class="entity-id">{change.entity_id}</span>
              <span class="row-note">{formatReasons(change.reasons)}</span>
            </button>
          ))}
        </div>
      </section>

      <section class="result-section">
        <h2>
          <AlertTriangle size={17} aria-hidden="true" />
          Check
        </h2>
        {artifacts.check.diagnostics.length === 0 ? (
          <p class="success-line">
            <CheckCircle2 size={16} aria-hidden="true" />
            No diagnostics
          </p>
        ) : (
          <div class="result-list">
            {artifacts.check.diagnostics.map((diagnostic) => (
              <button
                type="button"
                class="result-row diagnostic"
                key={`${diagnostic.code}-${diagnostic.file ?? "project"}-${diagnostic.line ?? 0}`}
                onClick={() => {
                  if (diagnostic.entity_id !== undefined) {
                    onSelectEntity(diagnostic.entity_id, true);
                  }
                }}
              >
                <span class="row-kind">{diagnostic.severity}</span>
                <span class="entity-id">{diagnostic.entity_id ?? diagnostic.code}</span>
                <span class="row-note">{diagnostic.message}</span>
              </button>
            ))}
          </div>
        )}
      </section>

      <section class="result-section">
        <h2>
          Comments
          {canEditComments && selectedEntityId !== "" && (
            <button type="button" class="icon-button" onClick={onCreateComment} aria-label="Add comment">
              <Plus size={15} aria-hidden="true" />
            </button>
          )}
        </h2>
        <div class="comment-list">
          {artifacts.comments.map((comment) => (
            <div
              class="comment-row"
              key={comment.id}
            >
              <button
                type="button"
                class="comment-select-button"
                onClick={() => {
                  const entityId = comment.entity_ids[0] ?? "";
                  if (entityId !== "") {
                    onSelectEntity(entityId, true);
                  }
                }}
              >
                <span>{comment.text}</span>
                <span class="comment-version">{commentVersionLabel(comment.binding_state ?? 'unbound')}</span>
              </button>
              <small>
                {comment.status}
                {canEditComments && (
                  <button
                    type="button"
                    class="comment-status-button"
                    onClick={(event) => {
                      event.stopPropagation();
                      onToggleCommentStatus(comment);
                    }}
                  >
                    {comment.status === "resolved" ? "Reopen" : "Resolve"}
                  </button>
                )}
              </small>
            </div>
          ))}
        </div>
      </section>
    </div>
  );
}

export function EntityDetails(props: {
  entityId: string;
  summary: {
    diagnostics: CheckDiagnostic[];
    changes: DiffChange[];
    comments: CommentRecord[];
  };
}) {
  const { entityId, summary } = props;
  return (
    <div class="detail-stack">
      <code>{entityId}</code>
      <section>
        <h3>Diff</h3>
        {summary.changes.length === 0 ? (
          <p class="muted">No diff entry.</p>
        ) : (
          summary.changes.map((change) => (
            <p class="detail-line" key={`${change.entity_id}-${change.kind}`}>
              <strong>{change.kind}</strong>
              <span>{formatReasons(change.reasons)}</span>
            </p>
          ))
        )}
      </section>
      <section>
        <h3>Check</h3>
        {summary.diagnostics.length === 0 ? (
          <p class="muted">No diagnostics.</p>
        ) : (
          summary.diagnostics.map((diagnostic) => (
            <p class="detail-line" key={`${diagnostic.code}-${diagnostic.line ?? 0}`}>
              <strong>{diagnostic.code}</strong>
              <span>{diagnostic.message}</span>
            </p>
          ))
        )}
      </section>
      <section>
        <h3>Comments</h3>
        {summary.comments.length === 0 ? (
          <p class="muted">No comments.</p>
        ) : (
          summary.comments.map((comment) => (
            <p class="detail-line" key={comment.id}>
              <strong>{comment.status}</strong>
              <span class="comment-version">{commentVersionLabel(comment.binding_state ?? 'unbound')}</span>
              <span>{comment.text}</span>
            </p>
          ))
        )}
      </section>
    </div>
  );
}

function commentVersionLabel(state: NonNullable<CommentRecord['binding_state']>): string {
  return {unbound:'Original version unrecorded',current:'Original entity unchanged',entity_changed:'Entity changed since comment',entity_deleted:'Original entity deleted',entity_moved:'Original entity moved to another drawing',source_changed:'Canonical source changed; review context',invalid:'Version metadata could not be verified'}[state];
}

function formatReasons(reasons: string[]): string {
  if (reasons.length === 0) {
    return "no semantic reason";
  }
  return reasons.join(", ");
}
