import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { pushEscLayer } from "../../escLayers";
import { useHistoryLayer } from "../../hooks/useHistoryLayer";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icChevronLeft, icChevronRight, icFolderTree } from "../../icons/glyphs.chat";
import { TasksPanel } from "./TasksPanel";
import type { SessionTasks } from "./useSessionTasks";
import "./delegation.css";

/** 手机没有右侧面板：输入框上方一行，点开是整页的列表和详情。 */
export function TasksPhone({ tasks, onInsertPrompt }: {
  tasks: SessionTasks | null; onInsertPrompt: (text: string) => void;
}) {
  const t = useT().delegation;
  const [open, setOpen] = useState(false);
  const [selected, setSelected] = useState<string | null>(null);
  const pill = useRef<HTMLButtonElement>(null);
  const shown = open && tasks !== null;
  const detail = shown && selected !== null;
  const close = () => { setOpen(false); setSelected(null); pill.current?.focus({ preventScroll: true }); };
  useHistoryLayer(shown, close);
  useHistoryLayer(detail, () => setSelected(null));
  // 外接键盘按 Esc 逐层退回，不落到下面的对话上。
  const back = useRef(() => {});
  back.current = () => { if (detail) setSelected(null); else close(); };
  useEffect(() => {
    if (!shown) return;
    const pop = pushEscLayer();
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented) return;
      event.preventDefault();
      back.current();
    };
    window.addEventListener("keydown", onKey);
    return () => { pop(); window.removeEventListener("keydown", onKey); };
  }, [shown]);
  if (!tasks) return null;
  const { pending, rest, running } = tasks.groups;
  const page: SessionTasks = { ...tasks, onSelectSession: (id) => { close(); tasks.onSelectSession(id); } };
  return <>
    <button type="button" className="task-pill" ref={pill} onClick={() => setOpen(true)}>
      <Icon glyph={icFolderTree} size={16} />
      <span>{t.title}</span>
      <span className="task-age">{running > 0 ? t.running(running) : pending.length > 0 ? "" : rest.length > 0 ? t.open(rest.length) : t.allEnded}</span>
      {pending.length > 0 && <strong>{t.pending(pending.length)}</strong>}
      <Icon glyph={icChevronRight} size={16} />
    </button>
    {/* 挂到 body：对话区是滚动容器，整页放在里面会被裁。 */}
    {shown && createPortal(<section className="m-subagent-page task-page" role="dialog" aria-modal="true" aria-label={t.title}>
      {!detail && !tasks.worker && <header className="task-head">
        <button type="button" className="icon-btn" aria-label={t.closePage} onClick={close}><Icon glyph={icChevronLeft} size={20} /></button>
        <h2>{t.title}</h2>
      </header>}
      <TasksPanel tasks={page} selected={selected} onSelect={setSelected}
        onInsertPrompt={(text) => { close(); onInsertPrompt(text); }} />
    </section>, document.body)}
  </>;
}
