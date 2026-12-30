import type { Artifacts, EditorEntity } from "./artifacts";
import type { Point } from "./view-fit";

export function applyOrtho(
  point: [number, number],
  base: [number, number] | null,
  enabled: boolean,
): [number, number] {
  if (!enabled || base === null) return point;
  return Math.abs(point[0] - base[0]) >= Math.abs(point[1] - base[1])
    ? [point[0], base[1]]
    : [base[0], point[1]];
}

export function entityAnchor(entity: EditorEntity | null): { x: number; y: number } {
  if (entity === null) {
    return { x: 0, y: 0 };
  }
  const record = entity as Record<string, unknown>;
  const points = Array.isArray(record.points) ? record.points : [];
  const candidate = record.center ?? record.at ?? record.p1 ?? points[0];
  if (Array.isArray(candidate) && candidate.length >= 2 &&
      typeof candidate[0] === "number" && typeof candidate[1] === "number") {
    return { x: candidate[0], y: candidate[1] };
  }
  return { x: 0, y: 0 };
}

export function asCadPoint(value: unknown): [number, number] | null {
  return Array.isArray(value) && value.length === 2 && value.every(n => typeof n === "number" && Number.isFinite(n)) ? value as [number, number] : null;
}

export function newDraftEntityId(): string {
  const alphabet = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";
  let value = 0n;
  for (const byte of crypto.getRandomValues(new Uint8Array(16))) value = (value << 8n) | BigInt(byte);
  let encoded = "";
  for (let i = 0; i < 26; i++) { encoded = alphabet[Number(value & 31n)] + encoded; value >>= 5n; }
  return `ent_${encoded}`;
}

export function dimensionReferences(value: unknown, entityId: string): boolean {
  if (value === null || typeof value !== "object") return false;
  if ("entity_id" in value && value.entity_id === entityId) return true;
  return Object.values(value).some(child => dimensionReferences(child, entityId));
}

export function entityVertices(entity: EditorEntity): [number, number][] {
  if (entity.type === "line") return [asCadPoint(entity.p1), asCadPoint(entity.p2)].filter((p): p is [number, number] => p !== null);
  if (entity.type === "polyline" && Array.isArray(entity.points)) return entity.points.map(asCadPoint).filter((p): p is [number, number] => p !== null);
  return [];
}

export function entityEditableInView(entity: EditorEntity, artifacts: Artifacts): boolean {
  const layer = artifacts.layers.layers.find(layer => layer.id === entity.layer);
  const group = artifacts.layers.groups.find(group => group.id === layer?.group);
  return layer !== undefined && layer.visible && !layer.locked && group?.visible !== false && group?.locked !== true;
}

export function offsetSide(entity: EditorEntity | undefined, point: [number, number]): number {
  if (entity === undefined) return 1;
  const center = asCadPoint(entity.center);
  if (center !== null && typeof entity.radius === "number") return pointArrayDistance(center, point) >= entity.radius ? 1 : -1;
  const vertices = entityVertices(entity);
  if (entity.type === "polyline" && entity.closed === true && vertices.length > 2 && pointArrayDistance(vertices[0], vertices[vertices.length - 1]) > 1e-9) vertices.push(vertices[0]);
  let best = Infinity, side = 1;
  for (let i = 1; i < vertices.length; i++) {
    const a = vertices[i - 1], b = vertices[i];
    const dx = b[0] - a[0], dy = b[1] - a[1], length2 = dx * dx + dy * dy;
    if (length2 === 0) continue;
    const t = Math.max(0, Math.min(1, ((point[0] - a[0]) * dx + (point[1] - a[1]) * dy) / length2));
    const distance = Math.hypot(point[0] - a[0] - t * dx, point[1] - a[1] - t * dy);
    if (distance < best) { best = distance; side = dx * (point[1] - a[1]) - dy * (point[0] - a[0]) >= 0 ? 1 : -1; }
  }
  return side;
}

export function translateEditorEntity(entity: EditorEntity, delta: [number, number]): EditorEntity | null {
  const result = structuredClone(entity);
  const move = (point: [number, number]): [number, number] => [point[0] + delta[0], point[1] + delta[1]];
  if (["line", "polyline"].includes(entity.type)) {
    if (entity.type === "line") { result.p1 = move(asCadPoint(entity.p1)!); result.p2 = move(asCadPoint(entity.p2)!); }
    else result.points = entityVertices(entity).map(move);
    return result;
  }
  for (const field of ["at", "center"]) {
    const point = asCadPoint(entity[field]);
    if (point !== null) { result[field] = move(point); return result; }
  }
  return null;
}

export function pointDistance(first: Point, second: Point): number {
  return Math.hypot(second.x - first.x, second.y - first.y);
}

export function pointArrayDistance(first: [number, number], second: [number, number]): number {
  return Math.hypot(second[0] - first[0], second[1] - first[1]);
}

export function pointAngle(center: [number, number], point: [number, number]): number {
  return (Math.atan2(point[1] - center[1], point[0] - center[0]) * 180) / Math.PI;
}

export function signedLineOffset(
  first: [number, number],
  second: [number, number],
  point: [number, number],
): number {
  const dx = second[0] - first[0];
  const dy = second[1] - first[1];
  const length = Math.hypot(dx, dy);
  return length === 0 ? 0 : ((point[0] - first[0]) * -dy + (point[1] - first[1]) * dx) / length;
}
