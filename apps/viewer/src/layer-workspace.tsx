import { useState } from "preact/hooks";
import { ChevronDown, ChevronRight, Eye, EyeOff, Layers3, Lock, RotateCcw, ScanSearch, Unlock } from "lucide-preact";
import { type LayerRulesPatch, type LayerWorkspaceState, emptyLayerWorkspace } from "./artifacts";

export function LayerWorkspace(props: {
  state: LayerWorkspaceState;
  canPersist: boolean;
  canRestore: boolean;
  onChange: (
    next: LayerWorkspaceState,
    patch: LayerRulesPatch,
    rememberVisibility?: boolean,
  ) => void | Promise<void>;
  onRestore: () => void | Promise<void>;
}) {
  const { state, canPersist, canRestore, onChange, onRestore } = props;
  const [query, setQuery] = useState("");
  const [usedOnly, setUsedOnly] = useState(true);
  const [collapsed, setCollapsed] = useState<Set<string>>(() => new Set());
  const normalizedQuery = query.trim().toLowerCase();

  function layersForGroup(groupId: string) {
    return state.layers.filter((layer) => (layer.group ?? "default") === groupId);
  }

  function toggleGroupExpanded(groupId: string) {
    setCollapsed((current) => {
      const next = new Set(current);
      if (next.has(groupId)) next.delete(groupId);
      else next.add(groupId);
      return next;
    });
  }

  function setLayerVisible(layerId: string, visible: boolean) {
    const next = {
      ...state,
      layers: state.layers.map((layer) => (layer.id === layerId ? { ...layer, visible } : layer)),
    };
    void onChange(next, { expectedRevision: state.revision, layers: [{ id: layerId, visible }] });
  }

  function setLayerLocked(layerId: string, locked: boolean) {
    const next = {
      ...state,
      layers: state.layers.map((layer) => (layer.id === layerId ? { ...layer, locked } : layer)),
    };
    void onChange(next, { expectedRevision: state.revision, layers: [{ id: layerId, locked }] });
  }

  function setGroupVisible(groupId: string, visible: boolean) {
    const isSyntheticDefault = groupId === "default" && state.layers.every((layer) => !layer.group);
    const childIds = isSyntheticDefault
      ? new Set(layersForGroup(groupId).map((layer) => layer.id))
      : new Set<string>();
    const next = {
      ...state,
      groups: state.groups.map((group) => (group.id === groupId ? { ...group, visible } : group)),
      layers: state.layers.map((layer) =>
        childIds.has(layer.id) ? { ...layer, visible } : layer,
      ),
    };
    void onChange(next, {
      expectedRevision: state.revision,
      groups: isSyntheticDefault ? [] : [{ id: groupId, visible }],
      layers: Array.from(childIds, (id) => ({ id, visible })),
    });
  }

  function setGroupLocked(groupId: string, locked: boolean) {
    const isSyntheticDefault = groupId === "default" && state.layers.every((layer) => !layer.group);
    const childIds = isSyntheticDefault
      ? new Set(layersForGroup(groupId).map((layer) => layer.id))
      : new Set<string>();
    const next = {
      ...state,
      groups: state.groups.map((group) => (group.id === groupId ? { ...group, locked } : group)),
      layers: state.layers.map((layer) =>
        childIds.has(layer.id) ? { ...layer, locked } : layer,
      ),
    };
    void onChange(next, {
      expectedRevision: state.revision,
      groups: isSyntheticDefault ? [] : [{ id: groupId, locked }],
      layers: Array.from(childIds, (id) => ({ id, locked })),
    });
  }

  function isolateLayer(layerId: string) {
    const updates = state.layers.map((layer) => ({ id: layer.id, visible: layer.id === layerId }));
    const next = {
      ...state,
      groups: state.groups.map((group) => ({
        ...group,
        visible: layersForGroup(group.id).some((layer) => layer.id === layerId),
      })),
      layers: state.layers.map((layer) => ({ ...layer, visible: layer.id === layerId })),
    };
    void onChange(
      next,
      {
        expectedRevision: state.revision,
        layers: updates,
        groups: next.groups.map((group) => ({ id: group.id, visible: group.visible })),
      },
      true,
    );
  }

  return (
    <section class="layer-workspace" aria-label="Layers">
      <div class="layer-heading">
        <h2>
          <Layers3 size={17} aria-hidden="true" />
          Layers
        </h2>
        <button
          type="button"
          class="icon-button compact"
          title="Restore visibility"
          aria-label="Restore visibility"
          disabled={!canRestore || !canPersist}
          onClick={() => void onRestore()}
        >
          <RotateCcw size={15} aria-hidden="true" />
        </button>
      </div>
      <div class="layer-filters">
        <input
          type="search"
          value={query}
          placeholder="Filter layers"
          aria-label="Filter layers"
          onInput={(event) => setQuery(event.currentTarget.value)}
        />
        <label>
          <input
            type="checkbox"
            checked={usedOnly}
            onChange={(event) => setUsedOnly(event.currentTarget.checked)}
          />
          Used only
        </label>
      </div>
      <div class="layer-groups">
        {state.groups.map((group) => {
          const layers = layersForGroup(group.id).filter((layer) => {
            if (usedOnly && layer.used_entity_count === 0) return false;
            if (normalizedQuery === "") return true;
            return `${layer.id} ${layer.name}`.toLowerCase().includes(normalizedQuery);
          });
          if (layers.length === 0 && (usedOnly || normalizedQuery !== "")) return null;
          const isCollapsed = collapsed.has(group.id);
          return (
            <section class="layer-group" key={group.id}>
              <div class="layer-group-row">
                <button
                  type="button"
                  class="icon-button compact"
                  aria-label={`${isCollapsed ? "Expand" : "Collapse"} ${group.name}`}
                  onClick={() => toggleGroupExpanded(group.id)}
                >
                  {isCollapsed ? <ChevronRight size={15} /> : <ChevronDown size={15} />}
                </button>
                <button
                  type="button"
                  class="icon-button compact"
                  aria-label={`${group.visible ? "Hide" : "Show"} group ${group.name}`}
                  disabled={!canPersist}
                  onClick={() => setGroupVisible(group.id, !group.visible)}
                >
                  {group.visible ? <Eye size={15} /> : <EyeOff size={15} />}
                </button>
                <strong title={`1/${group.scale_denominator}`}>{group.name}</strong>
                <button
                  type="button"
                  class="icon-button compact layer-lock"
                  aria-label={`${group.locked ? "Unlock" : "Lock"} group ${group.name}`}
                  disabled={!canPersist}
                  onClick={() => setGroupLocked(group.id, !group.locked)}
                >
                  {group.locked ? <Lock size={14} /> : <Unlock size={14} />}
                </button>
              </div>
              {!isCollapsed && (
                <div class="layer-list">
                  {layers.map((layer) => (
                    <div class={state.active_layer === layer.id ? "layer-row is-active" : "layer-row"} key={layer.id}>
                      <button
                        type="button"
                        class="icon-button compact"
                        aria-label={`${layer.visible ? "Hide" : "Show"} ${layer.name}`}
                        disabled={!canPersist}
                        onClick={() => setLayerVisible(layer.id, !layer.visible)}
                      >
                        {layer.visible ? <Eye size={14} /> : <EyeOff size={14} />}
                      </button>
                      <button
                        type="button"
                        class="layer-name"
                        title={layer.id}
                        disabled={!canPersist}
                        onClick={() =>
                          void onChange(
                            { ...state, active_layer: layer.id },
                            { expectedRevision: state.revision, activeLayer: layer.id },
                          )
                        }
                      >
                        <span>{layer.name}</span>
                        <small>{layer.used_entity_count}</small>
                      </button>
                      <button
                        type="button"
                        class="icon-button compact"
                        aria-label={`Isolate ${layer.name}`}
                        title="Isolate layer"
                        disabled={!canPersist}
                        onClick={() => isolateLayer(layer.id)}
                      >
                        <ScanSearch size={14} />
                      </button>
                      <button
                        type="button"
                        class="icon-button compact"
                        aria-label={`${layer.locked ? "Unlock" : "Lock"} ${layer.name}`}
                        disabled={!canPersist}
                        onClick={() => setLayerLocked(layer.id, !layer.locked)}
                      >
                        {layer.locked ? <Lock size={14} /> : <Unlock size={14} />}
                      </button>
                    </div>
                  ))}
                </div>
              )}
            </section>
          );
        })}
      </div>
    </section>
  );
}

export function layerWorkspaceFromSvg(svgText: string): LayerWorkspaceState {
  const document = new DOMParser().parseFromString(svgText, "image/svg+xml");
  if (document.querySelector("parsererror") !== null) {
    return emptyLayerWorkspace;
  }
  const counts = new Map<string, number>();
  document.querySelectorAll("[data-entity-id][data-layer]").forEach((element) => {
    const layer = element.getAttribute("data-layer");
    if (layer !== null && layer !== "") {
      counts.set(layer, (counts.get(layer) ?? 0) + 1);
    }
  });
  return {
    revision: "web-artifact",
    active_layer: null,
    groups: [
      {
        id: "default",
        name: "Default",
        order: 0,
        scale_denominator: 1,
        visible: true,
        locked: false,
      },
    ],
    layers: Array.from(counts.entries())
      .sort(([left], [right]) => left.localeCompare(right))
      .map(([id, used], order) => ({
        id,
        name: id,
        group: "default",
        order,
        visible: true,
        locked: false,
        printable: true,
        used_entity_count: used,
      })),
  };
}
