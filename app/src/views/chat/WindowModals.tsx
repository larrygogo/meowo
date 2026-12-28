/**
 * 对话窗的三个弹层（从 ChatWindow.tsx 原样搬出，行为不变）：
 * - RenameModal：重命名会话；
 * - QuickSwitcher：Ctrl/Cmd+K 命令面板（搜会话 + 搜并执行窗口命令）；
 * - ShortcutSheet：? 唤出的快捷键速查表。
 * 三者共用 AppModal 壳（G-3）：Esc 关、Tab 焦点循环、初始焦点、关闭归还焦点、背景 inert。
 */
import { useEffect, useMemo, useRef, useState } from "react";
import { getLiveSessionsPage, type LiveSession, liveSessionTone } from "../../api";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { parentSegment } from "../../paths";
import { isMac } from "../../platform";
import { AppModal } from "../AppModal";
import { busyProps } from "../../busyButton";

/** 重命名会话的独立 modal（用户指定，不做就地编辑）。Enter 保存、Esc/取消/点遮罩关闭；
 *  失败原因就地显示在弹层里，不静默吞。 */
export function RenameModal({ initial, onSubmit, onClose, t }: {
  initial: string;
  onSubmit: (title: string) => Promise<void>;
  onClose: () => void;
  t: ReturnType<typeof useT>;
}) {
  const [value, setValue] = useState(initial);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const submit = async () => {
    const title = value.trim();
    if (!title || saving) return;
    if (title === initial) { onClose(); return; }
    setSaving(true);
    setError(null);
    try {
      await onSubmit(title);
      onClose();
    } catch (e) {
      setError(formatBackendError(e, t.locale));
      setSaving(false);
    }
  };
  return (
    <AppModal label={t.sticker.renameTitle} onClose={onClose}>
      <div className="chat-modal-title">{t.sticker.renameTitle}</div>
      <input
        className="ns-input"
        autoFocus
        value={value}
        placeholder={t.sticker.renamePlaceholder}
        onChange={(event) => setValue(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "Enter" && !event.nativeEvent.isComposing) void submit();
        }}
      />
      {error && <div className="chat-modal-error" role="alert">{error}</div>}
      <div className="chat-modal-actions">
        <button type="button" className="ns-btn" onClick={onClose}>{t.newSession.cancel}</button>
        <button type="button" className="ns-btn btn-primary" disabled={!value.trim()} {...busyProps(saving, () => void submit())}>{t.chat.renameSave}</button>
      </div>
    </AppModal>
  );
}

/** 命令面板的命令条目：扁平一个数组由 ChatWindow 传入（专项明确不加插件化注册、
 *  不加最近使用排序）。keys 是右侧快捷键提示；没有全局快捷键的命令留空不渲染。 */
export interface PaletteCommand {
  id: string;
  label: string;
  keys?: string;
}

/** Ctrl/Cmd+K 命令面板：搜索 + 键盘导航直达任意会话，或搜索并执行窗口内命令
 *  （U1-14 专项：由「快速切换器」扩展而来，命令全部映射窗口已有动作）。会话查询
 *  下沉后端 search（与看板/侧栏同一条 LIKE）；命令就个位数条，客户端子串过滤。 */
export function QuickSwitcher({ activeId, commands, onPick, onCommand, onClose }: {
  activeId: number;
  commands: PaletteCommand[];
  onPick: (id: number) => void;
  onCommand: (id: string) => void;
  onClose: () => void;
}) {
  const t = useT();
  const [query, setQuery] = useState("");
  const [rows, setRows] = useState<LiveSession[]>([]);
  const [active, setActive] = useState(0);
  const seqRef = useRef(0);
  const listRef = useRef<HTMLDivElement>(null);
  // 首屏立即取（空查询 = 最近活跃），输入防抖 200ms；旧响应按序号丢弃。
  useEffect(() => {
    const seq = ++seqRef.current;
    const timer = window.setTimeout(() => {
      getLiveSessionsPage("all", query.trim() || null, null, 30)
        .then((page) => {
          if (seqRef.current !== seq) return;
          setRows(page.items);
          // 空查询按最近活跃排，第 0 条多半就是正在看的会话，打开就回车等于没切。默认选中第一个
          // 不是当前会话的（对照 Slack/VS Code 的「最近切换」，二期 #4）。有查询时人在找特定一条，仍选第 0 条。
          const other = query.trim() ? -1 : page.items.findIndex((row) => row.session.id !== activeId);
          setActive(Math.max(0, other));
          if (listRef.current) listRef.current.scrollTop = 0;
        })
        .catch(() => {});
    }, query ? 200 : 0);
    return () => window.clearTimeout(timer);
  }, [query, activeId]);
  // 空查询时命令组全列而非隐藏：命令只有个位数条，全列让「这不只是会话切换器」
  // 一眼可见（信息 scent），藏起来用户永远不知道还能搜命令。
  const filteredCommands = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return commands;
    return commands.filter((cmd) => cmd.label.toLowerCase().includes(q));
  }, [commands, query]);
  const pick = (id: number) => {
    onClose();
    if (id !== activeId) {
      onPick(id);
      // AppModal 卸载时会先归还焦点给原触发元素，延后一拍再通知主窗把焦点交给新会话输入框。
      window.setTimeout(() => {
        window.dispatchEvent(new CustomEvent("meowo-focus-composer", { detail: { sessionId: id } }));
      }, 0);
    }
  };
  // 执行命令与会话跳转同一条收尾路径：先关弹层（AppModal 卸载时把焦点归还给
  // 打开前的元素，通常是 composer），再执行——命令触发的视图切换不抢这拍焦点。
  const run = (id: string) => {
    onClose();
    onCommand(id);
  };
  // 键盘导航的平面索引跨两组：会话组在前（Ctrl+K 的老本行），命令组在后。
  // 组头小标签只是渲染分隔，不进索引、不参与 ↑↓。
  const total = rows.length + filteredCommands.length;
  // 查询变化收窄结果时旧 active 可能越界，渲染与按键统一用收敛后的值。
  const eff = total > 0 ? Math.min(active, total - 1) : 0;
  const scrollTo = (index: number) => {
    // 只在键盘导航时跟滚：mouseEnter 的 setActive 不滚——悬停在半可见项上
    // 会「滚动↔悬停」互相触发抖起来。jsdom 无 scrollIntoView，可选调用兜底。
    (listRef.current?.querySelector(`[data-idx="${index}"]`) as HTMLElement | null)?.scrollIntoView?.({ block: "nearest" });
  };
  // 同名项目消歧（与侧栏目录下拉同款，共用 parentSegment）：多个「codebase」并排时
  // 带上上一级目录。
  const metaOf = useMemo(() => {
    const counts = new Map<string, number>();
    for (const row of rows) counts.set(row.project_name, (counts.get(row.project_name) ?? 0) + 1);
    return (row: LiveSession) => {
      const name = row.project_name;
      if ((counts.get(name) ?? 0) <= 1 || !row.cwd) return name;
      const parent = parentSegment(row.cwd);
      return parent ? `${parent}/${name}` : name;
    };
  }, [rows]);
  return (
    <AppModal
      label={t.chat.switcherTitle}
      className="chat-switcher"
      onClose={onClose}
      onKeyDown={(event) => {
        if (event.key === "ArrowDown" || event.key === "ArrowUp") {
          event.preventDefault();
          if (total === 0) return;
          const next = (eff + (event.key === "ArrowDown" ? 1 : total - 1)) % total;
          setActive(next);
          scrollTo(next);
          return;
        }
        if (event.key === "Home" || event.key === "End") {
          event.preventDefault();
          if (total === 0) return;
          const next = event.key === "Home" ? 0 : total - 1;
          setActive(next);
          scrollTo(next);
          return;
        }
        if (event.key === "Enter" && !event.nativeEvent.isComposing) {
          event.preventDefault();
          if (eff < rows.length) {
            const row = rows[eff];
            if (row) pick(row.session.id);
          } else {
            const cmd = filteredCommands[eff - rows.length];
            if (cmd) run(cmd.id);
          }
        }
      }}
    >
      <input
        className="ns-input"
        autoFocus
        value={query}
        placeholder={t.chat.switcherPlaceholder}
        aria-label={t.chat.switcherTitle}
        onChange={(event) => {
          if ((event.nativeEvent as InputEvent).isComposing) return;
          setQuery(event.target.value);
        }}
        onCompositionEnd={(event) => setQuery(event.currentTarget.value)}
      />
      <div className="chat-switcher-list" ref={listRef} role="listbox" aria-label={t.chat.switcherTitle}>
        {total === 0 && <div className="chat-switcher-empty">{t.chat.switcherEmpty}</div>}
        {rows.length > 0 && (
          <>
            <div className="chat-switcher-group" role="presentation">{t.chat.switcherGroupSessions}</div>
            {rows.map((row, index) => {
              const tone = liveSessionTone(row);
              return (
                <button
                  type="button"
                  key={row.session.id}
                  role="option"
                  aria-selected={index === eff}
                  data-idx={index}
                  className={"chat-switcher-item" + (index === eff ? " is-active" : "") + (row.session.id === activeId ? " is-current" : "")}
                  onMouseEnter={() => setActive(index)}
                  onClick={() => pick(row.session.id)}
                >
                  <i className={`chat-sidebar-dot is-${tone}`} aria-hidden="true" />
                  <span className="chat-switcher-name">{row.task_title || t.sticker.waitingFirstInput}</span>
                  <span className="chat-switcher-meta">{metaOf(row)}</span>
                  {/* 未读点同侧栏（回合结束时你没在看，打开即清）；当前会话正在看，不标。 */}
                  {row.unread && row.session.id !== activeId && (
                    <i className="chat-sidebar-unread chat-switcher-unread" role="img" aria-label={t.chat.unread} />
                  )}
                </button>
              );
            })}
          </>
        )}
        {filteredCommands.length > 0 && (
          <>
            <div className="chat-switcher-group" role="presentation">{t.chat.switcherGroupCommands}</div>
            {filteredCommands.map((cmd, i) => {
              const index = rows.length + i;
              return (
                <button
                  type="button"
                  key={cmd.id}
                  role="option"
                  aria-selected={index === eff}
                  data-idx={index}
                  className={"chat-switcher-item" + (index === eff ? " is-active" : "")}
                  onMouseEnter={() => setActive(index)}
                  onClick={() => run(cmd.id)}
                >
                  <span className="chat-switcher-name">{cmd.label}</span>
                  {cmd.keys && <kbd className="chat-switcher-keys">{cmd.keys}</kbd>}
                </button>
              );
            })}
          </>
        )}
      </div>
    </AppModal>
  );
}

/// 键位的显示写法：清单按 Windows 写（Ctrl/Alt），mac 上换成 ⌘/⌥。监听本来就同认 ctrlKey 与
/// metaKey、Option 即 altKey，此前速查表在 mac 上照写 Ctrl，按了 Ctrl 反而不灵（二期 #8）。
export function displayKeys(keys: string, mac: boolean = isMac()): string {
  return mac ? keys.replace(/\bCtrl\b/g, "⌘").replace(/\bAlt\b/g, "⌥") : keys;
}

/// 按钮 tooltip 带上快捷键（「收起会话列表 Ctrl+B」）：工具栏开关原先只写名字，快捷键只能去速查表找（i17）。
/// 只进 data-tip，不进 aria-label：读屏名保持干净，测试与语音控制按名字找按钮。
export function tipWithKeys(label: string, keys: string): string {
  return `${label} ${displayKeys(keys)}`;
}

/** 对话窗速查表与设置页共用同一份清单，避免新增快捷键只补到其中一处。 */
/// 快捷键清单（唯一数据源）：`?` 速查表与设置页「快捷键」共用，分「窗口」「输入框」两组。
export function shortcutGroups(t: ReturnType<typeof useT>, mac: boolean = isMac()): { title: string; rows: Array<[string, string]> }[] {
  const groups: { title: string; rows: Array<[string, string]> }[] = [
    {
      title: t.chat.shortcutGroupWindow,
      rows: [
        // 搜会话交给 Ctrl+K（命令面板本就能搜会话）；Ctrl+F 在对话和终端里都是找字，
        // Ctrl+Shift+F 保留为别名（二期 #8，2026-11-10 leader 改定，推翻 C-17 的分工）。
        ["Ctrl+K", t.chat.shortcutSwitcher],
        ["Ctrl+N", t.chat.shortcutNewSession],
        ["Ctrl+B", t.chat.shortcutSidebar],
        ["Ctrl+1 / Ctrl+2", t.chat.shortcutViews],
        ["Ctrl+F / Ctrl+Shift+F", t.chat.shortcutFind],
        ["Alt+↑ / Alt+↓", t.chat.shortcutPrevNext],
        ["Alt+Shift+↓", t.chat.shortcutNextPending],
        ["Ctrl+Shift+B", t.chat.shortcutPanel],
        // 面板页签的三组键 ChatWindow 早已实现，清单漏了（UI 调研 i17）。
        ["Ctrl+Shift+G", t.chat.shortcutDiff],
        ["Ctrl+Shift+E", t.chat.shortcutFiles],
        ["Ctrl+Tab / Ctrl+Shift+Tab", t.chat.shortcutCycleTabs],
        ["Ctrl+`", t.chat.shortcutShell],
        ["Ctrl+T", t.chat.shortcutNewBrowser],
        ["Ctrl+W", t.chat.shortcutCloseTab],
        ["Ctrl+,", t.sticker.openSettings],
        ["?", t.chat.shortcutSheet],
      ],
    },
    {
      title: t.chat.shortcutGroupInput,
      rows: [
        ["Enter", t.chat.shortcutSend],
        ["Shift+Enter", t.chat.shortcutNewline],
        ["Ctrl+Enter", t.chat.shortcutInterruptSend],
        ["Tab / ↑↓", t.chat.shortcutSlashComplete],
        ["↑", t.chat.shortcutHistory],
        ["Esc", t.chat.shortcutDeny],
        // 审批卡上的数字徽标与空框 Esc 中断（走查 C-5、C-9）：键在 ChatWindow 的输入框里绑上了，速查表得写明。
        ["1 / 2", t.chat.shortcutApproveDigit],
        ["Esc", t.chat.shortcutInterrupt],
      ],
    },
  ];
  return groups.map((group) => ({ ...group, rows: group.rows.map(([keys, desc]) => [displayKeys(keys, mac), desc]) }));
}

/// 一组键位：「Ctrl+Shift+F」拆成一枚枚键帽（对照系统设置的写法），多套组合之间用「/」。
export function KeyCombos({ keys }: { keys: string }) {
  return (
    <span className="kbd-combos">
      {keys.split(" / ").map((combo, index) => (
        <span className="kbd-combo" key={combo}>
          {index > 0 && <span className="kbd-or">/</span>}
          {combo === "+" ? <kbd>+</kbd> : combo.split("+").map((key) => <kbd key={key}>{key}</kbd>)}
        </span>
      ))}
    </span>
  );
}

export function ShortcutList() {
  const t = useT();
  // 按组渲染并保留「窗口 / 输入框」标题：原先 flatMap 成一张平表，二十来行看不出哪些只在输入框里有效（i17）。
  return (
    <>
      {shortcutGroups(t).map((group) => (
        <section className="chat-shortcuts-group" key={group.title}>
          <div className="chat-shortcuts-group-title">{group.title}</div>
          <dl className="chat-shortcuts-list">
            {group.rows.map(([keys, desc]) => (
              // 同一个键可以有两种用途（Esc：有审批时拒绝、没有时中断），键位本身当 key 会撞。
              <div className="chat-shortcuts-row" key={`${keys} ${desc}`}>
                <dt>{keys.split(" / ").map((combo, i) => (
                  <span key={combo}>{i > 0 && " / "}<kbd>{combo}</kbd></span>
                ))}</dt>
                <dd>{desc}</dd>
              </div>
            ))}
          </dl>
        </section>
      ))}
      {/* 终端视图的让位说明:Ctrl+K/B/N/1/2 被应用导航占用、readline 编辑键失效——
          这些"静默失效"必须有一处写明,否则无从排查。 */}
      <div className="chat-shortcuts-note">{t.chat.shortcutTerminalNote(displayKeys("Ctrl"), isMac() ? "⌃" : "Ctrl")}</div>
    </>
  );
}

/** `?` 唤出的快捷键速查表：纯静态展示，Esc/点外关闭。 */
export function ShortcutSheet({ onClose }: { onClose: () => void }) {
  const t = useT();
  return (
    <AppModal label={t.chat.shortcutsTitle} className="chat-shortcuts" onClose={onClose}>
      <div className="chat-modal-title">{t.chat.shortcutsTitle}</div>
      <ShortcutList />
    </AppModal>
  );
}
