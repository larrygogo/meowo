import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties } from "react";
import { safeFileSrc } from "../../assetSrc";
import { AppModal } from "../AppModal";
import { useT } from "../../i18n";
import { busyProps } from "../../busyButton";
import { Icon } from "../../icons/Icon";
import { icCheck, icHand, icPencil, icPlus, icTrash } from "../../icons/glyphs";
import { icExpand, icMinus, icUndo } from "../../icons/glyphs.chat";
import "./imageAnnotator.css";

import type { AnnotationBox as Box } from "./drafts";
import { useAnnotationViewport } from "./useAnnotationViewport";
export { pointToImage } from "./useAnnotationViewport";

const BOX_COLOR = "#ff3b30";
/** 小于这个边长（原图像素）的拖动算误点，不成框。 */
const MIN_BOX = 6;

/// 截图标注：在图上拖出几个框，每个框写一句话，完成后把框和编号画进图里另存一张，
/// 文字按编号交给输入框（对照 Kimi 桌面端的「截图框选加评论」）。图和字分开给，
/// agent 看图时找得到编号，读字时知道指的是哪块。
export function ImageAnnotator({ path, label = "A", initialBoxes = [], onDone, onClose }: {
  label?: string;
  initialBoxes?: Box[];
  path: string;
  /** boxes 为空 = 用户没画框，调用方照原图处理。 */
  onDone: (result: { png: Blob | null; notes: string[]; boxes?: Box[] }) => void;
  onClose: () => void;
}) {
  const t = useT();
  const [image, setImage] = useState<ImageBitmap | null>(null);
  const [failed, setFailed] = useState(false);
  const [boxes, setBoxes] = useState<Box[]>(initialBoxes);
  const [draft, setDraft] = useState<Box | null>(null);
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState(false);
  const [active, setActive] = useState<number | null>(null);
  const noteRef = useRef<HTMLDivElement>(null);
  const history = useRef<Box[][]>([]);
  const [focusNote, setFocusNote] = useState(true);
  const changeBoxes = (next: Box[]) => {
    history.current.push(boxes);
    setBoxes(next);
  };
  const undo = () => {
    const previous = history.current.pop();
    if (previous) {
      setActive(null);
      setBoxes(previous);
    }
  };
  const {
    stageRef, viewportRef, canvasRef, room, scale, ratio, offset, step, reset, canZoomIn, canZoomOut,
    setPan, panning, events,
  } = useAnnotationViewport(image, saving, {
    dismiss: () => setActive(null),
    draft: (start, end) => setDraft(normalizeBox(start, end)),
    cancel: () => setDraft(null),
    finish: (start, end, touch) => {
      const box = normalizeBox(start, end);
      if (box.w < MIN_BOX || box.h < MIN_BOX) return;
      setFocusNote(!touch);
      setActive(boxes.length);
      changeBoxes([...boxes, box]);
    },
  });

  // 走 asset 协议读回原图：协议带同源 CORS 头，画进 canvas 不会被污染，toBlob 才导得出来。
  // fetch 归 CSP 的 connect-src 管（<img> 归 img-src），tauri.conf.json 里两处都要放行 asset。
  // 0.6.16 只放了 img-src，正式版标注窗一律「图片读取失败」；dev 走 devUrl 不带 CSP，测不出来。
  useEffect(() => {
    let cancelled = false;
    let loaded: ImageBitmap | undefined;
    const url = safeFileSrc(path);
    if (!url) {
      setFailed(true);
      return;
    }
    fetch(url)
      .then((response) => (response.ok ? response.blob() : Promise.reject(new Error(String(response.status)))))
      .then((blob) => createImageBitmap(blob))
      .then((bitmap) => {
        if (cancelled) { bitmap.close(); return; }
        loaded = bitmap;
        setImage(bitmap);
      })
      .catch(() => { if (!cancelled) setFailed(true); });
    return () => {
      cancelled = true;
      loaded?.close();
    };
  }, [path]);

  useLayoutEffect(() => {
    if (image) canvasRef.current?.getContext("2d")?.drawImage(image, 0, 0);
  }, [image, canvasRef]);

  // 说明浮在选框旁，优先留出下方继续框选。缩放、滚动画布或软键盘改变可用高度后重新贴边。
  useLayoutEffect(() => {
    const note = noteRef.current;
    const stage = stageRef.current;
    const target = stage?.querySelector<HTMLElement>(".chat-annotator-box.is-active");
    if (!note || !stage || !target) return;
    const place = () => {
      const bounds = stage.getBoundingClientRect();
      const box = target.getBoundingClientRect();
      const x = box.left - bounds.left + (box.width - note.offsetWidth) / 2;
      const above = box.top - bounds.top - note.offsetHeight - 28;
      const below = box.bottom - bounds.top + 10;
      const limit = bounds.height - note.offsetHeight - 8;
      note.style.left = Math.max(8, Math.min(x, bounds.width - note.offsetWidth - 8)) + "px";
      note.style.top = Math.max(8, Math.min(above >= 8 ? above : below, limit)) + "px";
    };
    place();
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(place);
    observer?.observe(target);
    observer?.observe(note);
    return () => observer?.disconnect();
  }, [active, room, scale, offset.x, offset.y, stageRef]);

  const closeNote = () => {
    stageRef.current?.querySelector<HTMLButtonElement>(".chat-annotator-box.is-active button")?.focus({ preventScroll: true });
    setActive(null);
  };

  const finish = async () => {
    if (!image || boxes.length === 0) {
      onDone({ png: null, notes: [] });
      return;
    }
    setSaving(true);
    setSaveError(false);
    // 导出用原图尺寸重画一遍，不用屏幕上缩小过的画布：小字和细节不能因为标注变糊。
    let png: Blob | null = null;
    try {
      const canvas = document.createElement("canvas");
      canvas.width = image.width;
      canvas.height = image.height;
      const ctx = canvas.getContext("2d");
      if (ctx) {
        ctx.drawImage(image, 0, 0);
        drawBoxes(ctx, boxes, label);
        png = await new Promise<Blob | null>(resolve => canvas.toBlob(resolve, "image/png"));
      }
    } catch {
      // 超大截图超出 WebView 画布限制时，保留标注供重试。
      png = null;
    }
    setSaving(false);
    if (!png) {
      setSaveError(true);
      return;
    }
    onDone({ png, boxes, notes: boxes.map((box) => box.note.trim()) });
  };

  const chat = t.chat;
  return (
    <AppModal
      label={chat.annotateTitle}
      className="chat-annotator"
      onClose={onClose}
      onKeyDown={(event) => {
        if (!(event.target instanceof HTMLInputElement) && (event.ctrlKey || event.metaKey) &&
          event.key.toLowerCase() === "z" && !event.shiftKey) {
          event.preventDefault();
          undo();
          return;
        }
        if (active === null) return;
        if (event.key === "Escape" || (event.key === "Enter" && event.target instanceof HTMLInputElement)) {
          event.preventDefault();
          event.stopPropagation();
          closeNote();
        }
      }}
    >
      <div className="chat-annotator-head">
        <Icon glyph={icPencil} size={16} />
        <div className="chat-modal-title">{chat.annotateTitle} {label}</div>
        {image && (
          <>
            <span className="chat-annotator-size">{image.width} × {image.height}</span>
            <div className="chat-annotator-tools">
              <div className="chat-annotator-zoom">
                <button type="button" className="icon-btn" aria-label={chat.zoomOut} data-tip={chat.zoomOut}
                  disabled={!canZoomOut} onClick={() => step(1 / 1.25)}>
                  <Icon glyph={icMinus} size={14} />
                </button>
                <button type="button" className="icon-btn chat-annotator-percent" aria-label={chat.zoomReset}
                  data-tip={chat.zoomReset} onClick={() => reset(1)}>{Math.round(ratio * 100)}%</button>
                <button type="button" className="icon-btn" aria-label={chat.zoomIn} data-tip={chat.zoomIn}
                  disabled={!canZoomIn} onClick={() => step(1.25)}>
                  <Icon glyph={icPlus} size={14} />
                </button>
              </div>
              <button type="button" className="icon-btn" aria-label={chat.zoomFit} data-tip={chat.zoomFit}
                onClick={() => reset(null)}>
                <Icon glyph={icExpand} size={16} />
              </button>
            </div>
          </>
        )}
      </div>
      {failed ? (
        <div className="chat-modal-error">{chat.annotateLoadFailed}</div>
      ) : (
        <div
          className="chat-annotator-stage"
          ref={stageRef}
          style={{
            "--annotation-width": Math.min(1120, Math.max(500, (image?.width ?? 0) / room.dpr + 40)) + "px",
            "--annotation-height": Math.max(284, (image?.height ?? 0) / room.dpr + 40) + "px",
            "--annotation-color": BOX_COLOR,
          } as CSSProperties}
        >
          <div className={"chat-annotator-viewport" + (panning ? " is-panning" : "")} ref={viewportRef} {...events}>
            <div className="chat-annotator-sheet" style={{
              left: (room.width - (image?.width ?? 0) * scale) / 2 + offset.x,
              top: (room.height - (image?.height ?? 0) * scale) / 2 + offset.y,
            }}>
              <canvas
                ref={canvasRef}
                width={image?.width}
                height={image?.height}
                style={{ width: image ? image.width * scale : undefined, imageRendering: Number.isInteger(ratio) ? "pixelated" : "auto" }}
                aria-label={chat.annotateTitle}
              />
              {(draft ? [...boxes, draft] : boxes).map((box, index) => (
                <div key={index} className={"chat-annotator-box" + (active === index ? " is-active" : "")}
                  style={{ left: box.x * scale, top: box.y * scale, width: box.w * scale, height: box.h * scale }}>
                  {box !== draft && (
                    <button
                      type="button"
                      className="chat-annotator-badge"
                      style={image && (image.width - box.x) * scale < 32 ? { right: 0 } : undefined}
                      aria-label={[chat.annotateNote(label + (index + 1)), box.note].filter(Boolean).join(" · ")}
                      data-tip={box.note || undefined}
                      aria-expanded={active === index}
                      onClick={() => { setFocusNote(true); setActive(active === index ? null : index); }}
                    >{label}{index + 1}</button>
                  )}
                </div>
              ))}
            </div>
          </div>
          {active !== null && (
            <div className="chat-annotator-note" key={active} ref={noteRef}>
              <input
                type="text"
                autoFocus={focusNote}
                aria-label={chat.annotateNote(label + (active + 1))}
                value={boxes[active].note}
                placeholder={chat.annotateNotePlaceholder}
                onChange={(event) => {
                  const note = event.target.value;
                  setBoxes(list => list.map((box, i) => i === active ? { ...box, note } : box));
                }}
              />
              <button type="button" className="icon-btn" aria-label={chat.annotateRemove} data-tip={chat.annotateRemove}
                onClick={() => {
                  changeBoxes(boxes.filter((_, i) => i !== active));
                  setActive(null);
                }}>
                <Icon glyph={icTrash} size={16} />
              </button>
              <button type="button" className="btn-primary" aria-label={chat.annotateSave} data-tip={chat.annotateSave} onClick={closeNote}>
                <Icon glyph={icCheck} size={16} />
              </button>
            </div>
          )}
        </div>
      )}
      {!failed && <div className="chat-annotator-gesture">{chat.annotateTouch}</div>}
      {saveError && <div className="chat-modal-error" role="alert">{chat.annotateSaveFailed}</div>}
      <div className="chat-modal-actions">
        {!failed && (
          <div className="chat-annotator-modes">
            <button type="button" aria-pressed={!panning} data-tip={chat.annotateHint}
              onClick={() => { setActive(null); setPan(false); }}>
              <Icon glyph={icPencil} size={16} />{chat.annotateDraw}
            </button>
            <button type="button" aria-pressed={panning} data-tip={chat.annotatePanHint}
              onClick={() => { setActive(null); setPan(true); }}>
              <Icon glyph={icHand} size={16} />{chat.annotateMove}
            </button>
            <button type="button" className="icon-btn" aria-label={chat.annotateUndo} data-tip={chat.annotateUndo}
              disabled={!history.current.length} onClick={undo}>
              <Icon glyph={icUndo} size={16} />
            </button>
          </div>
        )}
        <button type="button" className="ns-btn" onClick={onClose}>{chat.annotateCancel}</button>
        {!failed && (
          <button type="button" className="ns-btn btn-primary" disabled={!image} {...busyProps(saving, () => void finish())}>
            {boxes.length > 0 ? chat.annotateDone : chat.annotateSkip}
          </button>
        )}
      </div>
    </AppModal>
  );
}

function normalizeBox(a: { x: number; y: number }, b: { x: number; y: number }): Box {
  return { x: Math.min(a.x, b.x), y: Math.min(a.y, b.y), w: Math.abs(a.x - b.x), h: Math.abs(a.y - b.y), note: "" };
}

/// 编号和线宽按原图短边定，导出的大图上也看得清。
function drawBoxes(ctx: CanvasRenderingContext2D, boxes: readonly Box[], label: string) {
  const line = Math.max(2, Math.round(Math.min(ctx.canvas.width, ctx.canvas.height) / 300));
  const badge = line * 9;
  ctx.save();
  boxes.forEach((box, index) => {
    const { x, y } = box;
    ctx.strokeStyle = BOX_COLOR;
    ctx.lineWidth = line;
    ctx.strokeRect(x, y, box.w, box.h);
    // 编号贴在框的左上角外侧；贴着图顶时放进框里，不然会被裁掉。
    const text = label + (index + 1);
    const width = badge * (text.length * 0.5 + 0.4);
    const bx = Math.max(0, Math.min(x, ctx.canvas.width - width));
    const by = y >= badge ? y - badge : Math.max(0, Math.min(y, ctx.canvas.height - badge));
    ctx.fillStyle = BOX_COLOR;
    ctx.fillRect(bx, by, width, badge);
    ctx.fillStyle = "#fff";
    ctx.font = `600 ${Math.round(badge * 0.7)}px system-ui, sans-serif`;
    ctx.textAlign = "center";
    ctx.textBaseline = "middle";
    ctx.fillText(text, bx + width / 2, by + badge / 2);
  });
  ctx.restore();
}
