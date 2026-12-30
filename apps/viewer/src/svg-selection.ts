import type { Point } from "./view-fit";

export function closestEntityId(target: EventTarget | null): string | null {
  return target instanceof Element
    ? target.closest("[data-entity-id]")?.getAttribute("data-entity-id") ?? null
    : null;
}

export function entitiesInArea(svg: SVGSVGElement, start: Point, end: Point, crossing: boolean): Set<string> {
  const area = {
    minX: Math.min(start.x, end.x),
    minY: Math.min(-start.y, -end.y),
    maxX: Math.max(start.x, end.x),
    maxY: Math.max(-start.y, -end.y),
  };
  const ids = new Set<string>();
  svg.querySelectorAll("[data-entity-id][data-bbox]").forEach((element) => {
    if (element.closest('[data-layer-visible="false"]') !== null) return;
    for (let ancestor: Element | null = element; ancestor !== null; ancestor = ancestor.parentElement) {
      const style = getComputedStyle(ancestor);
      if (style.display === "none" || style.visibility === "hidden" || style.visibility === "collapse") return;
      if (ancestor === svg) break;
    }
    const values = element.getAttribute("data-bbox")?.split(",").map(Number);
    const id = element.getAttribute("data-entity-id");
    if (id === null || values === undefined || values.length !== 4 || values.some((value) => !Number.isFinite(value))) return;
    const [minX, minY, maxX, maxY] = values;
    const matches = crossing
      ? maxX >= area.minX && minX <= area.maxX && maxY >= area.minY && minY <= area.maxY
      : minX >= area.minX && maxX <= area.maxX && minY >= area.minY && maxY <= area.maxY;
    if (matches) ids.add(id);
  });
  return ids;
}
