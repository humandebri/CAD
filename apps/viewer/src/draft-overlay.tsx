import type { ComponentChildren } from "preact";
import type { SnapCandidate } from "./artifacts";
import { formatViewBox, type ViewBox } from "./view-fit";

export type EditorMode =
  | "endpoint" | "stretch" | "rectangle" | "fillet" | "chamfer" | "rectangular_array" | "create_block"
  | "select"
  | "move"
  | "copy"
  | "line"
  | "polyline"
  | "circle"
  | "arc"
  | "text"
  | "dimension"
  | "rotate"
  | "scale"
  | "mirror"
  | "offset"
  | "trim"
  | "extend"
  | "point"
  | "insert_block"
  | "edit_block"
  | "hatch"
  | "layout"
  | "print_preview";

export function EditorToolButton(props: {
  mode: EditorMode;
  active: EditorMode;
  label: string;
  icon: ComponentChildren;
  onSelect: (mode: EditorMode) => void;
}) {
  return (
    <button
      type="button"
      class={props.active === props.mode ? "icon-button is-active" : "icon-button"}
      aria-label={props.label}
      title={props.label}
      aria-pressed={props.active === props.mode}
      onClick={() => props.onSelect(props.mode)}
    >
      {props.icon}
    </button>
  );
}

export function DraftOverlay(props: {
  viewBox: ViewBox;
  points: Array<[number, number]>;
  snap: SnapCandidate | null;
}) {
  const points = props.points.map(([x, y]) => `${x},${-y}`).join(" ");
  const snap = props.snap?.point;
  const markerSize = props.viewBox.width / 180;
  return (
    <svg
      class="draft-overlay"
      viewBox={formatViewBox(props.viewBox)}
      preserveAspectRatio="xMinYMin meet"
      aria-hidden="true"
    >
      {props.points.length > 1 && (
        <polyline points={points} fill="none" stroke="#007c89" stroke-width={markerSize / 4} />
      )}
      {props.points.map(([x, y], index) => (
        <circle key={`${x}:${y}:${index}`} cx={x} cy={-y} r={markerSize / 3} fill="#007c89" />
      ))}
      {snap !== undefined && (
        <g transform={`translate(${snap[0]} ${-snap[1]})`}>
          <circle r={markerSize} fill="none" stroke="#d04a00" stroke-width={markerSize / 4} />
          <path d={`M ${-markerSize} 0 H ${markerSize} M 0 ${-markerSize} V ${markerSize}`} stroke="#d04a00" stroke-width={markerSize / 4} />
        </g>
      )}
    </svg>
  );
}
