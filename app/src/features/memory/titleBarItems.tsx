/// 标题栏贡献：记忆徽标（书签 + 条数），点开是锚定弹层：搜索、列表，点一条原地看正文。只读。
/// 读的是会话实际使用的那份记忆目录（后端 memory_scope::session_memory，与启动注入共用同一判定），
/// 宿主不认 agent 身份：后端对没有记忆能力的 agent 返回 null，这里就不出徽标。
/// 手机端不出：两条命令不在远程桥的放行名单里，也没有「在文件夹中显示」。
import { lazy, Suspense, useCallback, useEffect, useRef, useState } from "react";
import { sessionMemory } from "../../api";
import type { MemoryListDto } from "../../generated/contracts/MemoryListDto";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icMemory } from "../../icons/glyphs.chat";
import { remoteUi } from "../../remoteMode";
import { titleCollapse } from "../titleBar/titleOverflow";
import type { ToolbarItem } from "../toolbarSlot/types";

/** 关着弹层时多久重读一次条数：会话里新写的记忆不用重启就能看到（V5）。打开弹层时另读一次。 */
const POLL_MS = 30_000;

const MemoryPopover = lazy(() => import("./MemoryPopover"));


/** 会话的记忆列表：会话变了重读，之后每 30 秒（窗口可见时）重读一次；refresh 给打开弹层时用。 */
export function useSessionMemory(sessionId: number, enabled: boolean): { list: MemoryListDto | null; refresh: () => void } {
  const [list, setList] = useState<MemoryListDto | null>(null);
  const seq = useRef(0);
  const refresh = useCallback(() => {
    if (!enabled || sessionId <= 0) return;
    const my = ++seq.current;
    sessionMemory(sessionId).then((l) => { if (my === seq.current) setList(l); }).catch(() => {});
  }, [sessionId, enabled]);
  useEffect(() => {
    seq.current++;
    setList(null);
    if (!enabled || sessionId <= 0) return;
    refresh();
    const timer = window.setInterval(() => { if (document.visibilityState !== "hidden") refresh(); }, POLL_MS);
    return () => window.clearInterval(timer);
  }, [sessionId, enabled, refresh]);
  return { list, refresh };
}

export function useMemoryTitleItems({ sessionId }: { sessionId: number }): ToolbarItem[] {
  const t = useT();
  const enabled = !remoteUi();
  const { list, refresh } = useSessionMemory(sessionId, enabled);
  const [open, setOpen] = useState(false);
  const chipRef = useRef<HTMLButtonElement | null>(null);
  // 换会话时收起，别把上一个会话的弹层留在新会话上。
  useEffect(() => setOpen(false), [sessionId]);
  // 条数只算还在的文件：索引写了、文件却没了的那条会话读不到，不算「在用」。
  const count = list?.exists ? list.entries.filter((e) => !e.missing).length : 0;
  // 目录还没建、条数为 0、自动记忆关了，都照样出入口（淡一档），点开说清楚是哪种：用户要能分清
  // 「还没有记忆」和「这家 Agent 不支持记忆」（后者后端返回 null，才不出）。
  const show = enabled && !!list;
  const quiet = count === 0 || !!list?.disabled;
  const tip = list?.disabled ? t.chat.memoryOffTip : count === 0 ? t.chat.memoryEmptyTip : t.chat.memoryChipTip(count);
  const toggle = () => { if (!open) refresh(); setOpen(!open); };
  return [{
    id: "memory",
    group: "3_memory",
    order: 10,
    when: show,
    collapse: titleCollapse("memory"),
    render: () => (
      <>
        <button
          ref={chipRef}
          type="button"
          className={"tb-git mem-chip" + (open ? " is-active" : "") + (quiet ? " is-quiet" : "")}
          aria-label={tip}
          aria-pressed={open}
          aria-haspopup="dialog"
          data-tip={open ? undefined : tip}
          onClick={toggle}
        >
          <Icon glyph={icMemory} size={14} />
          <span className="mem-chip-num">{count}</span>
        </button>
        {open && list && <Suspense fallback={null}><MemoryPopover sessionId={sessionId} list={list} anchor={chipRef} onClose={() => setOpen(false)} /></Suspense>}
      </>
    ),
    // 收进 ⋯ 后徽标仍在 DOM 里（插槽只让它不可见），弹层照常挂在它下面、锚到标题栏右上。
    menu: () => [{ key: "memory", label: tip, icon: <Icon glyph={icMemory} size={14} />, onClick: toggle, checked: open }],
  }];
}

