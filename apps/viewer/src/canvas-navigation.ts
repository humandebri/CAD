import { useRef, useState } from "preact/hooks";
import { beginWheelHistory, committedWheelPrevious, swapPreviousView } from "./view-history";
import {
  type BBox, type Point, type ViewBox, bboxFromElements, computeFitSvgViewBox,
  computeFitViewBox, GESTURE_THRESHOLD_PX, MAX_ZOOM_SCALE, MIN_ZOOM_SCALE,
  parseViewBox, viewBoxZoomScale, wheelDeltaToScaleFactor, zoomViewBoxAtPoint,
} from "./view-fit";

const WHEEL_HISTORY_DELAY_MS = 150;

export function useCanvasNavigation(isDragging: () => boolean) {
  const [baseViewBox, setBaseViewBox] = useState<ViewBox | null>(null);
  const [currentViewBox, setCurrentViewBox] = useState<ViewBox | null>(null);
  const [previousViewBox, setPreviousViewBox] = useState<ViewBox | null>(null);
  const drawingStageRef = useRef<HTMLDivElement>(null);
  const svgSurfaceRef = useRef<HTMLDivElement>(null);
  const currentViewBoxRef = useRef<ViewBox | null>(null);
  const wheelHistoryStart = useRef<ViewBox | null>(null);
  const wheelHistoryTimer = useRef<number | null>(null);

  function replaceCurrentViewBox(nextViewBox: ViewBox) {
    currentViewBoxRef.current = nextViewBox;
    setCurrentViewBox(nextViewBox);
  }

  function clearPendingWheelHistory() {
    if (wheelHistoryTimer.current !== null) {
      window.clearTimeout(wheelHistoryTimer.current);
      wheelHistoryTimer.current = null;
    }
    wheelHistoryStart.current = null;
  }

  function commitPendingWheelHistory() {
    if (wheelHistoryTimer.current !== null) {
      window.clearTimeout(wheelHistoryTimer.current);
      wheelHistoryTimer.current = null;
    }
    const startViewBox = wheelHistoryStart.current;
    const current = currentViewBoxRef.current;
    wheelHistoryStart.current = null;
    const previous = committedWheelPrevious(startViewBox, current);
    if (previous !== null) {
      setPreviousViewBox(previous);
    }
  }

  /** Discrete navigation replaces the one-step history with the current view. */
  function applyViewBox(nextViewBox: ViewBox) {
    const current = currentViewBoxRef.current;
    if (current === null || sameViewBox(current, nextViewBox)) {
      return;
    }
    clearPendingWheelHistory();
    setPreviousViewBox(current);
    replaceCurrentViewBox(nextViewBox);
  }

  function resetView() {
    if (baseViewBox !== null) {
      applyViewBox(baseViewBox);
    }
  }

  function zoomBy(factor: number) {
    const current = currentViewBoxRef.current;
    if (baseViewBox === null || current === null) {
      return;
    }
    const currentScale = viewBoxZoomScale(baseViewBox, current);
    const zoom = zoomViewBoxAtPoint({
      baseViewBox,
      currentViewBox: current,
      targetScale: currentScale * factor,
      focusPoint: viewBoxCenter(current),
      minScale: MIN_ZOOM_SCALE,
      maxScale: MAX_ZOOM_SCALE,
    });
    if (zoom !== null) {
      applyViewBox(zoom.viewBox);
    }
  }

  function zoomToContent() {
    const fit = contentFitViewBox();
    if (fit !== null) {
      applyViewBox(fit);
    }
  }

  function contentFitViewBox(): ViewBox | null {
    const svg = currentSvgElement();
    if (svg === null) {
      return null;
    }
    const content = bboxFromElements(
      Array.from(svg.querySelectorAll("[data-entity-id][data-bbox]")).filter(
        (element) => element.getAttribute("data-layer-visible") !== "false",
      ),
    );
    return content === null ? null : fittedCadBBoxViewBox(content);
  }

  function focusSelectedEntity(entityId: string) {
    const svg = currentSvgElement();
    if (svg === null) {
      return;
    }
    const matchedElements: Element[] = [];
    svg.querySelectorAll("[data-entity-id][data-bbox]").forEach((element) => {
      if (element.getAttribute("data-entity-id") === entityId) {
        if (element.getAttribute("data-layer-visible") !== "false") {
          matchedElements.push(element);
        }
      }
    });
    const content = bboxFromElements(matchedElements);
    if (content === null) {
      return;
    }
    const fit = fittedCadBBoxViewBox(content);
    if (fit !== null) {
      applyViewBox(fit);
    }
  }

  function currentSvgElement(): SVGSVGElement | null {
    const surface = svgSurfaceRef.current;
    if (surface === null) {
      return null;
    }
    return surface.querySelector("svg");
  }

  function fittedCadBBoxViewBox(content: BBox): ViewBox | null {
    const stage = drawingStageRef.current;
    if (stage === null || baseViewBox === null) {
      return null;
    }
    const stageRect = stage.getBoundingClientRect();
    const fit = computeFitViewBox({
      stage: { width: stageRect.width, height: stageRect.height },
      baseViewBox,
      content,
      maxScale: MAX_ZOOM_SCALE,
    });
    return fit?.viewBox ?? null;
  }

  function clientPointToSvg(point: Point): Point | null {
    const svg = currentSvgElement();
    const screenMatrix = svg?.getScreenCTM();
    if (screenMatrix === null || screenMatrix === undefined) {
      return null;
    }
    try {
      const transformed = new DOMPoint(point.x, point.y).matrixTransform(screenMatrix.inverse());
      if (!Number.isFinite(transformed.x) || !Number.isFinite(transformed.y)) {
        return null;
      }
      return { x: transformed.x, y: transformed.y };
    } catch {
      return null;
    }
  }

  function applyZoomArea(startClient: Point, endClient: Point): boolean {
    const stage = drawingStageRef.current;
    if (
      stage === null ||
      baseViewBox === null ||
      Math.abs(endClient.x - startClient.x) < GESTURE_THRESHOLD_PX ||
      Math.abs(endClient.y - startClient.y) < GESTURE_THRESHOLD_PX
    ) {
      return false;
    }
    const startSvg = clientPointToSvg(startClient);
    const endSvg = clientPointToSvg(endClient);
    if (startSvg === null || endSvg === null) {
      return false;
    }
    const stageRect = stage.getBoundingClientRect();
    const fit = computeFitSvgViewBox({
      stage: { width: stageRect.width, height: stageRect.height },
      baseViewBox,
      content: pointsToBBox(startSvg, endSvg),
      paddingPx: 0,
      maxScale: MAX_ZOOM_SCALE,
    });
    if (fit === null) {
      return false;
    }
    applyViewBox(fit.viewBox);
    return true;
  }

  function goToPreviousView() {
    const swapped = swapPreviousView(currentViewBoxRef.current, previousViewBox);
    if (swapped === null) {
      return;
    }
    clearPendingWheelHistory();
    setPreviousViewBox(swapped.previous);
    replaceCurrentViewBox(swapped.current);
  }

  function handleWheel(event: WheelEvent) {
    event.preventDefault();
    if (isDragging()) {
      return;
    }
    const stage = drawingStageRef.current;
    const current = currentViewBoxRef.current;
    if (stage === null || baseViewBox === null || current === null) {
      return;
    }
    const stageRect = stage.getBoundingClientRect();
    const factor = wheelDeltaToScaleFactor(event.deltaY, event.deltaMode, stageRect.height);
    const focusPoint = clientPointToSvg({ x: event.clientX, y: event.clientY });
    if (factor === null || focusPoint === null) {
      return;
    }
    const currentScale = viewBoxZoomScale(baseViewBox, current);
    const zoom = zoomViewBoxAtPoint({
      baseViewBox,
      currentViewBox: current,
      targetScale: currentScale * factor,
      focusPoint,
      minScale: MIN_ZOOM_SCALE,
      maxScale: MAX_ZOOM_SCALE,
    });
    if (zoom === null || sameViewBox(current, zoom.viewBox)) {
      return;
    }

    // A stream of trackpad or wheel events is one reversible navigation step.
    wheelHistoryStart.current = beginWheelHistory(wheelHistoryStart.current, current);
    if (wheelHistoryTimer.current !== null) {
      window.clearTimeout(wheelHistoryTimer.current);
    }
    replaceCurrentViewBox(zoom.viewBox);
    wheelHistoryTimer.current = window.setTimeout(
      commitPendingWheelHistory,
      WHEEL_HISTORY_DELAY_MS,
    );
  }

  return {
    replaceCurrentViewBox,
    clearPendingWheelHistory,
    applyViewBox,
    resetView,
    zoomBy,
    zoomToContent,
    focusSelectedEntity,
    currentSvgElement,
    clientPointToSvg,
    applyZoomArea,
    goToPreviousView,
    handleWheel,
    baseViewBox,
    setBaseViewBox,
    currentViewBox,
    setCurrentViewBox,
    previousViewBox,
    setPreviousViewBox,
    currentViewBoxRef,
    drawingStageRef,
    svgSurfaceRef,
  };
}

function viewBoxCenter(viewBox: ViewBox): Point {
  return {
    x: viewBox.minX + viewBox.width / 2,
    y: viewBox.minY + viewBox.height / 2,
  };
}

function pointsToBBox(first: Point, second: Point): BBox {
  return {
    minX: Math.min(first.x, second.x),
    minY: Math.min(first.y, second.y),
    maxX: Math.max(first.x, second.x),
    maxY: Math.max(first.y, second.y),
  };
}

export function parseSvgViewBox(svgText: string | undefined): ViewBox | null {
  if (svgText === undefined) {
    return null;
  }
  const document = new DOMParser().parseFromString(svgText, "image/svg+xml");
  if (document.querySelector("parsererror") !== null) {
    return null;
  }
  return parseViewBox(document.documentElement.getAttribute("viewBox"));
}

export function sameViewBox(left: ViewBox, right: ViewBox): boolean {
  return (
    left.minX === right.minX &&
    left.minY === right.minY &&
    left.width === right.width &&
    left.height === right.height
  );
}
