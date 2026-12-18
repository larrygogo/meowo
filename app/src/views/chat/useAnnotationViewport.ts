import { useEffect, useLayoutEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { imeComposing } from "../../ime";

type Point = { x: number; y: number };
type View = Point & { zoom: number | null };
type Gesture = { center: Point; distance: number };
type Drag = { mode: "pan" | "draw"; start: Point; id: number };

const centered: View = { zoom: null, x: 0, y: 0 };
const MAX_ZOOM = 8;

function twoFingers(points: Map<number, Point>): Gesture {
  const [a, b] = points.values();
  return {
    center: { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 },
    distance: Math.max(1, Math.hypot(a.x - b.x, a.y - b.y)),
  };
}

// 前后两个锚点对应同一个图像像素。滚轮时锚点固定，双指时跟着指尖中点一起移动。
function zoomAround(view: View, fit: number, factor: number, from: Point, to: Point): View {
  const previous = view.zoom ?? fit;
  const zoom = Math.max(Math.min(fit, 0.1), Math.min(MAX_ZOOM, previous * factor));
  const k = zoom / previous;
  return { zoom, x: to.x - (from.x - view.x) * k, y: to.y - (from.y - view.y) * k };
}

export function useAnnotationViewport(image: ImageBitmap | null, saving: boolean, handlers: {
  dismiss: () => void;
  draft: (start: Point, end: Point) => void;
  cancel: () => void;
  finish: (start: Point, end: Point, touch: boolean) => void;
}) {
  const stageRef = useRef<HTMLDivElement>(null);
  const viewportRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const [room, setRoom] = useState({ width: 0, height: 0, dpr: window.devicePixelRatio || 1 });
  const [view, setView] = useState<View>(centered);
  const [pan, setPan] = useState(false);
  const [space, setSpace] = useState(false);
  const pointers = useRef(new Map<number, Point>());
  const pinch = useRef<Gesture | null>(null);
  const drag = useRef<Drag | null>(null);
  const panning = pan || space;

  useLayoutEffect(() => {
    const stage = stageRef.current;
    if (!stage) return;
    const measure = () => setRoom({
      width: stage.clientWidth, height: stage.clientHeight, dpr: window.devicePixelRatio || 1,
    });
    measure();
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(measure);
    observer?.observe(stage);
    window.addEventListener("resize", measure);
    return () => {
      observer?.disconnect();
      window.removeEventListener("resize", measure);
    };
  }, []);

  const available = image && room.width > 32 && room.height > 32
    ? Math.min((room.width - 32) * room.dpr / image.width, (room.height - 32) * room.dpr / image.height)
    : 1;
  // 高像素密度手机上小图按整数倍铺开，避免只有手指宽，又保留小字的像素边缘。
  const touch = window.matchMedia?.("(pointer: coarse)").matches;
  const fit = touch && available >= 1
    ? Math.min(3, Math.floor(available))
    : Math.min(1, available);
  const ratio = view.zoom ?? fit;
  const scale = ratio / room.dpr;
  // 允许把边角拖到画面中央，同时保留一截可抓取的图像。
  const constrain = (value: number, size: number, pixels: number) => {
    const bound = Math.max(0, (size + pixels * scale) / 2 - 40);
    return Math.max(-bound, Math.min(bound, value));
  };
  const offset = {
    x: constrain(view.x, room.width, image?.width ?? 0),
    y: constrain(view.y, room.height, image?.height ?? 0),
  };
  const step = (factor: number) => setView(prev => zoomAround(prev, fit, factor, centered, centered));
  const reset = (zoom: number | null) => setView({ ...centered, zoom });

  useEffect(() => {
    const viewport = viewportRef.current;
    if (!viewport) return;
    const onWheel = (event: WheelEvent) => {
      event.preventDefault();
      if (pointers.current.size || !event.deltaY) return;
      const rect = viewport.getBoundingClientRect();
      const at = { x: event.clientX - rect.left - rect.width / 2, y: event.clientY - rect.top - rect.height / 2 };
      const unit = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? rect.height : 1;
      const speed = event.ctrlKey ? 0.01 : 0.002;
      const factor = Math.exp(-event.deltaY * unit * speed);
      setView(prev => zoomAround(prev, fit, factor, at, at));
    };
    const down = (event: KeyboardEvent) => {
      if (imeComposing(event) || event.ctrlKey || event.metaKey || event.altKey ||
        event.target instanceof HTMLInputElement || event.target instanceof HTMLTextAreaElement) return;
      if (event.code !== "Space") return;
      if (event.target instanceof HTMLButtonElement && event.target.matches(":focus-visible") && !viewport.matches(":hover")) return;
      event.preventDefault();
      setSpace(true);
    };
    const up = (event: KeyboardEvent) => { if (event.code === "Space") setSpace(false); };
    const blur = () => setSpace(false);
    const prevent = (event: Event) => event.preventDefault();
    viewport.addEventListener("wheel", onWheel, { passive: false });
    viewport.addEventListener("gesturestart", prevent);
    viewport.addEventListener("gesturechange", prevent);
    window.addEventListener("keydown", down);
    window.addEventListener("keyup", up);
    window.addEventListener("blur", blur);
    return () => {
      viewport.removeEventListener("wheel", onWheel);
      viewport.removeEventListener("gesturestart", prevent);
      viewport.removeEventListener("gesturechange", prevent);
      window.removeEventListener("keydown", down);
      window.removeEventListener("keyup", up);
      window.removeEventListener("blur", blur);
    };
  }, [fit]);

  const at = (e: ReactPointerEvent<HTMLDivElement>) => {
    const rect = e.currentTarget.getBoundingClientRect();
    return { x: e.clientX - rect.left - rect.width / 2, y: e.clientY - rect.top - rect.height / 2 };
  };
  const imagePoint = (e: ReactPointerEvent<HTMLDivElement>) => {
    const canvas = canvasRef.current!;
    return pointToImage(canvas.getBoundingClientRect(), canvas, { x: e.clientX, y: e.clientY });
  };
  const onPointerDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (!image || saving || e.button > 1 || pointers.current.size >= 2) return;
    if ((e.target as HTMLElement).closest("button") && !panning) return;
    e.preventDefault();
    e.currentTarget.setPointerCapture?.(e.pointerId);
    handlers.dismiss();
    const point = at(e);
    pointers.current.set(e.pointerId, point);
    if (pointers.current.size === 2) {
      drag.current = null;
      handlers.cancel();
      pinch.current = twoFingers(pointers.current);
    } else if (panning || e.button === 1 || e.target !== canvasRef.current) {
      drag.current = { mode: "pan", id: e.pointerId, start: { x: point.x - offset.x, y: point.y - offset.y } };
    } else {
      drag.current = { mode: "draw", id: e.pointerId, start: imagePoint(e) };
    }
  };
  const onPointerMove = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (!pointers.current.has(e.pointerId)) return;
    const point = at(e);
    pointers.current.set(e.pointerId, point);
    const last = pinch.current;
    const action = drag.current;
    if (last) {
      const next = twoFingers(pointers.current);
      setView(prev => zoomAround(prev, fit, next.distance / last.distance, last.center, next.center));
      pinch.current = next;
    } else if (action?.mode === "pan") {
      setView(prev => ({ ...prev, x: point.x - action.start.x, y: point.y - action.start.y }));
    } else if (action?.mode === "draw") {
      handlers.draft(action.start, imagePoint(e));
    }
  };
  const end = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (!pointers.current.delete(e.pointerId)) return;
    // 双指先后松开，剩下的手指要重新按下才能开始画框。
    pinch.current = null;
    const action = drag.current;
    drag.current = null;
    handlers.cancel();
    if (action?.mode === "draw" && action.id === e.pointerId && e.type === "pointerup") {
      handlers.finish(action.start, imagePoint(e), e.pointerType === "touch");
    }
  };

  return {
    stageRef, viewportRef, canvasRef, room, ratio, scale, offset, panning, setPan, step, reset,
    canZoomIn: ratio < MAX_ZOOM, canZoomOut: ratio > Math.min(fit, 0.1),
    events: { onPointerDown, onPointerMove, onPointerUp: end, onPointerCancel: end, onLostPointerCapture: end },
  };
}


export function pointToImage(
  rect: { left: number; top: number; width: number; height: number },
  image: { width: number; height: number },
  client: { x: number; y: number },
) {
  const x = client.x - rect.left;
  const y = client.y - rect.top;
  return {
    x: Math.min(image.width, Math.max(0, rect.width > 0 ? x / rect.width * image.width : x)),
    y: Math.min(image.height, Math.max(0, rect.height > 0 ? y / rect.height * image.height : y)),
  };
}
