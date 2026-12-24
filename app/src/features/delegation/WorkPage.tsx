import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { pushEscLayer } from "../../escLayers";
import { useHistoryLayer } from "../../hooks/useHistoryLayer";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icChevronLeft } from "../../icons/glyphs.chat";
import { reassignWith, TasksPanel } from "./TasksPanel";
import type { SessionTasks } from "./useSessionTasks";
import { WorkGroups, type SessionWork } from "./WorkGroups";

/** 手机没有右侧面板：列表和执行者的详情都在这一整页里。 */
export function WorkPage({ work, onInsertPrompt, onClose }: {
  work: SessionWork; onInsertPrompt: (text: string) => void; onClose: () => void;
}) {
  const t = useT();
  const { workers } = work;
  const [selected, setSelected] = useState<string | null>(null);
  const detail = selected !== null && !!workers?.all.some((task) => task.taskId === selected);
  useHistoryLayer(true, onClose);
  useHistoryLayer(detail, () => setSelected(null));
  // 外接键盘按 Esc 逐层退回，不落到下面的对话上。
  const back = useRef(() => {});
  back.current = () => { if (detail) setSelected(null); else onClose(); };
  useEffect(() => {
    const pop = pushEscLayer();
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented) return;
      event.preventDefault();
      back.current();
    };
    window.addEventListener("keydown", onKey);
    return () => { pop(); window.removeEventListener("keydown", onKey); };
  }, []);
  const page: SessionTasks | null = workers && { ...workers, onSelectSession: (id) => { onClose(); workers.onSelectSession(id); } };
  const insert = (text: string) => { onClose(); onInsertPrompt(text); };
  // 挂到 body：对话区是滚动容器，整页放在里面会被裁。
  return createPortal(<section className="m-subagent-page task-page" role="dialog" aria-modal="true" aria-label={t.delegation.work}>
    {detail ? <TasksPanel tasks={page} selected={selected} onSelect={setSelected} onInsertPrompt={insert} /> : <>
      <header className="task-head">
        <button type="button" className="icon-btn" aria-label={t.delegation.closePage} onClick={onClose}><Icon glyph={icChevronLeft} size={20} /></button>
        <h2>{t.delegation.work}</h2>
      </header>
      <WorkGroups work={{ ...work, workers: page }} onOpenWorker={setSelected} onReassign={reassignWith(insert, t)} onOpened={onClose} />
    </>}
  </section>, document.body);
}
