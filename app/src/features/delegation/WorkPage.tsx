import { useEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { pushEscLayer, topEscLayer } from "../../escLayers";
import { FOCUSABLE, restoreFocus, useFocusOrigin } from "../../focusRestore";
import { useHistoryLayer } from "../../hooks/useHistoryLayer";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icChevronLeft } from "../../icons/glyphs.chat";
import { reassignWith, TasksPanel } from "./TasksPanel";
import type { SessionTasks } from "./useSessionTasks";
import { WorkGroups, type SessionWork } from "./WorkGroups";

const inertCounts = new WeakMap<Element, number>();

/** 手机没有右侧面板：列表和执行者的详情都在这一整页里。 */
export function WorkPage({ work, onInsertPrompt, onClose }: {
  work: SessionWork; onInsertPrompt: (text: string) => void; onClose: () => void;
}) {
  const t = useT();
  const { workers } = work;
  const pageRef = useRef<HTMLElement>(null);
  const origin = useFocusOrigin();
  const [selected, setSelected] = useState<string | null>(null);
  const lastOpenedRef = useRef<string | null>(null);
  const prevDetailRef = useRef(false);
  const detail = selected !== null && !!workers?.all.some((task) => task.taskId === selected);
  const openWorker = (taskId: string) => {
    lastOpenedRef.current = taskId;
    setSelected(taskId);
  };
  useHistoryLayer(true, onClose);
  useHistoryLayer(detail, () => setSelected(null));
  // 背景 inert 与焦点归还（同 AppModal，确保 aria-modal="true" 真正隔离背后页面）。
  useEffect(() => {
    const el = pageRef.current;
    if (!el) return;
    const siblings = Array.from(document.body.children).filter((node) => node !== el);
    for (const node of siblings) {
      inertCounts.set(node, (inertCounts.get(node) ?? 0) + 1);
      node.setAttribute("inert", "");
    }
    if (!el.contains(document.activeElement)) {
      (el.querySelector<HTMLElement>(FOCUSABLE) ?? el).focus({ preventScroll: true });
    }
    return () => {
      for (const node of siblings) {
        const next = Math.max(0, (inertCounts.get(node) ?? 1) - 1);
        if (next === 0) {
          inertCounts.delete(node);
          node.removeAttribute("inert");
        } else {
          inertCounts.set(node, next);
        }
      }
      if (document.activeElement === document.body || el.contains(document.activeElement)) {
        restoreFocus(origin);
      }
    };
  }, [origin]);
  // 进入详情聚焦返回钮，退回列表恢复之前打开的那一行焦点。
  useEffect(() => {
    const el = pageRef.current;
    if (!el || prevDetailRef.current === detail) return;
    prevDetailRef.current = detail;
    if (detail) {
      el.querySelector<HTMLElement>(".task-back")?.focus({ preventScroll: true });
      return;
    }
    const target = lastOpenedRef.current ? el.querySelector<HTMLElement>(`[data-task="${lastOpenedRef.current}"]`) : null;
    (target ?? el.querySelector<HTMLElement>(FOCUSABLE))?.focus({ preventScroll: true });
  }, [detail]);
  // 外接键盘按 Esc 逐层退回，不落到下面的对话上；嵌套浮层在顶层时让位。
  const back = useRef(() => {});
  back.current = () => { if (detail) setSelected(null); else onClose(); };
  useEffect(() => {
    const token = Symbol("work-page");
    const pop = pushEscLayer(token);
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented || !topEscLayer(token)) return;
      event.preventDefault();
      back.current();
    };
    window.addEventListener("keydown", onKey);
    return () => { pop(); window.removeEventListener("keydown", onKey); };
  }, []);
  const onTrapKeyDown = (event: ReactKeyboardEvent<HTMLElement>) => {
    if (event.key !== "Tab") return;
    const el = pageRef.current;
    if (!el) return;
    const items = Array.from(el.querySelectorAll<HTMLElement>(FOCUSABLE));
    if (items.length === 0) return;
    event.preventDefault();
    const cur = items.indexOf(document.activeElement as HTMLElement);
    const next = event.shiftKey
      ? cur <= 0 ? items.length - 1 : cur - 1
      : cur < 0 || cur === items.length - 1 ? 0 : cur + 1;
    items[next]?.focus({ preventScroll: true });
  };
  const page: SessionTasks | null = workers && { ...workers, onSelectSession: (id) => { onClose(); workers.onSelectSession(id); } };
  const insert = (text: string) => { onClose(); onInsertPrompt(text); };
  // 挂到 body：对话区是滚动容器，整页放在里面会被裁。
  return createPortal(<section ref={pageRef} tabIndex={-1} className="m-subagent-page task-page" role="dialog" aria-modal="true" aria-label={t.delegation.work} onKeyDown={onTrapKeyDown}>
    {detail ? <TasksPanel tasks={page} selected={selected} onSelect={setSelected} onInsertPrompt={insert} /> : <>
      <header className="task-head">
        <button type="button" className="icon-btn" aria-label={t.delegation.closePage} onClick={onClose}><Icon glyph={icChevronLeft} size={20} /></button>
        <h2>{t.delegation.work}</h2>
      </header>
      <WorkGroups work={{ ...work, workers: page }} onOpenWorker={openWorker} onReassign={reassignWith(insert, t)} onOpened={onClose} />
    </>}
  </section>, document.body);
}
