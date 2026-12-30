import { useEffect, useState } from "preact/hooks";
import { type EditorEntity, type LayerWorkspaceState } from "./artifacts";

type PropertyPath = Array<string | number>;

export function EntityPropertyEditor(props: {
  entity: EditorEntity;
  layers: LayerWorkspaceState;
  pens: string[];
  message: string;
  onReplace: (entity: EditorEntity) => void;
  onTranslate: (delta: [number, number], duplicate: boolean) => void;
  onDelete: () => void;
}) {
  const [draft, setDraft] = useState<EditorEntity>(() => structuredClone(props.entity));
  const [dx, setDx] = useState(0);
  const [dy, setDy] = useState(0);
  const layer = props.layers.layers.find((candidate) => candidate.id === props.entity.layer);
  const group = props.layers.groups.find((candidate) => candidate.id === (layer?.group ?? "default"));
  const editable = layer?.visible !== false && layer?.locked !== true && group?.visible !== false && group?.locked !== true;
  const leaves = editableLeaves(draft);

  useEffect(() => {
    setDraft(structuredClone(props.entity));
  }, [props.entity]);

  function update(path: PropertyPath, value: unknown) {
    setDraft((current) => setPathValue(current, path, value));
  }

  return (
    <section class="entity-editor" aria-label="Entity properties">
      <h3>{draft.type} properties</h3>
      <label class="property-row">
        <span>layer</span>
        <select value={draft.layer} disabled={!editable} onChange={(event) => update(["layer"], event.currentTarget.value)}>
          {props.layers.layers.map((candidate) => (
            <option value={candidate.id} key={candidate.id}>{candidate.name}</option>
          ))}
        </select>
      </label>
      <label class="property-row">
        <span>pen</span>
        <select value={draft.pen ?? ""} disabled={!editable} onChange={(event) => update(["pen"], event.currentTarget.value || null)}>
          <option value="">Layer default</option>
          {props.pens.map((pen) => <option value={pen} key={pen}>{pen}</option>)}
        </select>
      </label>
      {leaves.map((leaf) => (
        <label class="property-row" key={leaf.path.join(".")}>
          <span>{leaf.path.join(".")}</span>
          {typeof leaf.value === "boolean" ? (
            <input type="checkbox" checked={leaf.value} disabled={!editable} onChange={(event) => update(leaf.path, event.currentTarget.checked)} />
          ) : (
            <input
              type={typeof leaf.value === "number" ? "number" : "text"}
              step={typeof leaf.value === "number" ? "any" : undefined}
              value={leaf.value === null ? "" : String(leaf.value)}
              disabled={!editable}
              onInput={(event) => {
                const value = typeof leaf.value === "number"
                  ? Number(event.currentTarget.value)
                  : event.currentTarget.value;
                update(leaf.path, value);
              }}
            />
          )}
        </label>
      ))}
      <div class="entity-actions">
        <button type="button" disabled={!editable} onClick={() => props.onReplace(draft)}>Apply</button>
        <button type="button" disabled={!editable} onClick={props.onDelete}>Delete</button>
      </div>
      <div class="translate-controls">
        <label>dx<input type="number" step="any" value={dx} onInput={(event) => setDx(Number(event.currentTarget.value))} /></label>
        <label>dy<input type="number" step="any" value={dy} onInput={(event) => setDy(Number(event.currentTarget.value))} /></label>
        <button type="button" disabled={!editable} onClick={() => props.onTranslate([dx, dy], false)}>Move</button>
        <button type="button" disabled={!editable} onClick={() => props.onTranslate([dx, dy], true)}>Copy</button>
      </div>
      {props.message !== "" && <p class="editor-message">{props.message}</p>}
    </section>
  );
}

function editableLeaves(entity: EditorEntity): Array<{ path: PropertyPath; value: string | number | boolean | null }> {
  const output: Array<{ path: PropertyPath; value: string | number | boolean | null }> = [];
  const ignored = new Set(["schema_version", "id", "type", "layer", "pen"]);
  function visit(value: unknown, path: PropertyPath) {
    if (path.length === 1 && ignored.has(String(path[0]))) {
      return;
    }
    if (value === null || typeof value === "string" || typeof value === "number" || typeof value === "boolean") {
      output.push({ path, value });
      return;
    }
    if (Array.isArray(value)) {
      value.forEach((item, index) => visit(item, [...path, index]));
      return;
    }
    if (typeof value === "object") {
      Object.entries(value as Record<string, unknown>).forEach(([key, item]) => visit(item, [...path, key]));
    }
  }
  Object.entries(entity).forEach(([key, value]) => visit(value, [key]));
  return output;
}

function setPathValue(entity: EditorEntity, path: PropertyPath, value: unknown): EditorEntity {
  const next = structuredClone(entity) as Record<string, unknown>;
  let target: Record<string | number, unknown> | unknown[] = next;
  path.slice(0, -1).forEach((segment) => {
    target = (target as Record<string | number, Record<string | number, unknown> | unknown[]>)[segment];
  });
  (target as Record<string | number, unknown>)[path[path.length - 1]] = value;
  return next as EditorEntity;
}
