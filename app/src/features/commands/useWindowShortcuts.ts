import { useEffect, useRef, useState, type Dispatch, type MutableRefObject, type SetStateAction } from "react";
import { getLiveSessionsPage, liveSessionTone, openNewSessionWindow } from "../../api";
import type { useT } from "../../i18n";
import { imeComposing } from "../../ime";
import { remoteUi } from "../../remoteMode";
import { attentionTone, nextAttentionSession } from "../../views/chat/nextAttention";
import { rememberViewPref } from "../../views/chat/viewPref";
import { isSidebarToggleKey } from "../../views/terminalKeys";

type T = ReturnType<typeof useT>;
type View = "chat" | "terminal";

export type WindowShortcutsDeps = {
  /** 应用内设置页开着（渲染期由装配层写入）：除 Ctrl+, 外的快捷键都不响应。 */
  settingsOpenRef: MutableRefObject<boolean>;
  openSettingsRef: MutableRefObject<(section?: string | null) => void>;
  closeSettingsRef: MutableRefObject<() => void>;
  /** 设置页团队子页有未保存改动：Ctrl+, 不直接关，交给 settingsTeamHoldRef 拦。 */
  settingsTeamDirtyRef: MutableRefObject<boolean>;
  settingsTeamHoldRef: MutableRefObject<(() => void) | null>;
  /** 当前视图（对话 / 终端），按下键那一刻读。 */
  viewRef: MutableRefObject<View>;
  /** 收展侧栏（窄窗手机是回列表页），按下键那一刻读最新的。 */
  toggleSidebarRef: MutableRefObject<() => void>;
  /** 切视图（装配层 useCallback([]) 包出来的，引用稳定）。 */
  setView: (view: View) => void;
};

/**
 * 对话窗的窗口级快捷键（均带 Ctrl/Cmd 或在输入框外，不与输入冲突），以及它们开合的三个弹层开关：
 * Ctrl/Cmd+F 在当前内容里找字、Ctrl/Cmd+, 开合设置页（手机不拦）、? 快捷键速查表、Ctrl/Cmd+K 命令面板、
 * B 收展侧栏、1/2 对话/终端视图、N 新建会话。Alt 切会话的两条见 useSessionSwitchShortcuts。
 *
 * 两个 keydown 监听按原先的先后注册（先找字，再其余），并且必须排在输入框「直接打字」
 * 重定向（useTypingRedirect）之前：? 要先被这里拦下，不能被当成正文塞进输入框。
 */
export function useWindowShortcuts(deps: WindowShortcutsDeps) {
  const {
    settingsOpenRef, openSettingsRef, closeSettingsRef, settingsTeamDirtyRef, settingsTeamHoldRef,
    viewRef, toggleSidebarRef, setView,
  } = deps;
  // 区内搜索（TranscriptSearch）的开关：Ctrl/Cmd+Shift+F 或命令面板打开，Esc / 点正文关闭。
  const [searchOpen, setSearchOpen] = useState(false);
  // Ctrl/Cmd+F 在当前内容里找字：对话视图开对话内搜索，终端视图开终端搜索（与浏览器、
  // VS Code、Slack 一致，二期 #8 推翻 C-17 的「F 找会话、Shift+F 找字」分工）。Ctrl+Shift+F
  // 保留为别名。此前两个监听各管一半，Ctrl+F 那个没排除 Shift，按 Ctrl+Shift+F 会连带
  // 展开侧栏、把焦点抢去会话搜索框。焦点已在 xterm 里时让位给它自己的键处理（同一动作）。
  const terminalFindRef = useRef<(() => void) | null>(null);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (settingsOpenRef.current) return;
      if (!(e.ctrlKey || e.metaKey) || e.altKey || e.code !== "KeyF") return;
      if (document.activeElement?.closest(".managed-terminal")) return;
      e.preventDefault();
      if (viewRef.current === "terminal") terminalFindRef.current?.();
      else setSearchOpen(true);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 入参都是装配层的 ref 对象，引用稳定
  }, []);
  // Ctrl/Cmd+K 命令面板（QuickSwitcher：搜会话 + 搜并执行窗口命令，U1-14 专项）。
  const [switcherOpen, setSwitcherOpen] = useState(false);
  // ? 打开快捷键速查表（输入框内的 ? 是正文，不拦）。
  const [shortcutsOpen, setShortcutsOpen] = useState(false);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // Ctrl+, / Cmd+, 开合应用内设置页（远程手机端无桌面设置页不拦截）。
      if ((e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && e.code === "Comma" && !remoteUi()) {
        e.preventDefault();
        if (settingsOpenRef.current) {
          if (settingsTeamDirtyRef.current) settingsTeamHoldRef.current?.();
          else closeSettingsRef.current();
        } else {
          openSettingsRef.current();
        }
        return;
      }
      if (settingsOpenRef.current) return;
      if (e.key === "?" && !e.ctrlKey && !e.metaKey && !e.altKey) {
        const el = document.activeElement;
        if (el instanceof HTMLElement && (el.tagName === "TEXTAREA" || el.tagName === "INPUT" || el.isContentEditable)) return;
        e.preventDefault();
        setShortcutsOpen(true);
        return;
      }
      if (!(e.ctrlKey || e.metaKey) || e.altKey || e.shiftKey) return;
      if (e.code === "KeyK") {
        e.preventDefault();
        // 同键开合（VS Code/Slack 惯例）：已开着时再按一次是「收起」，不是无操作。
        setSwitcherOpen((open) => !open);
      } else if (e.code === "KeyB") {
        // 焦点在托管终端里的 Ctrl+B 归 claude（转后台），xterm 已经发了 \x02（Ctrl+B 的控制字节），这里不再收侧栏。
        if (!isSidebarToggleKey(e, document.activeElement)) return;
        e.preventDefault();
        toggleSidebarRef.current();
      } else if (e.code === "Digit1" && !remoteUi()) {
        e.preventDefault();
        rememberViewPref("chat");
        setView("chat");
      } else if (e.code === "Digit2" && !remoteUi()) {
        e.preventDefault();
        rememberViewPref("terminal");
        setView("terminal");
      } else if (e.code === "KeyN") {
        e.preventDefault();
        void openNewSessionWindow().catch(() => {});
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  // eslint-disable-next-line react-hooks/exhaustive-deps -- setView 是装配层 useCallback([]) 包出来的，其余是 ref，引用稳定
  }, []);
  return {
    searchOpen, setSearchOpen,
    switcherOpen, setSwitcherOpen,
    shortcutsOpen, setShortcutsOpen,
    /** 终端视图的「找字」入口，由终端组件写入（findRef）。 */
    terminalFindRef,
  };
}

export type SessionSwitchShortcutsDeps = {
  settingsOpenRef: MutableRefObject<boolean>;
  /** 侧栏当前显示顺序的镜像（ChatSidebar 写入；收起时为空）。 */
  sidebarOrderRef: MutableRefObject<number[]>;
  /** 同一份镜像里「待处理或出错」的会话。 */
  sidebarAttentionRef: MutableRefObject<Set<number>>;
  activeSessionRef: MutableRefObject<number>;
  /** 新建页 / 管理页让位（来自 useMainPages，引用稳定）。 */
  leavePages: () => void;
  resetTo: (id: number) => void;
  setCopyNotice: Dispatch<SetStateAction<{ text: string; long?: boolean } | null>>;
  tRef: MutableRefObject<T>;
};

/**
 * Alt 切会话的两条窗口快捷键：Alt+↑/↓ 上一条/下一条，Alt/Option+Shift+↓ 下一个待处理的会话。
 * 两个监听按原先的先后注册，依赖只认 resetTo（同原来）。
 */
export function useSessionSwitchShortcuts(deps: SessionSwitchShortcutsDeps) {
  const { settingsOpenRef, sidebarOrderRef, sidebarAttentionRef, activeSessionRef, leavePages, resetTo, setCopyNotice, tRef } = deps;
  // Alt+↑/↓ 切到侧栏里的上一条/下一条会话（对照 Kimi 的「上一条/下一条」）：按用户眼前的
  // 顺序走（分组、筛选、排序都算上，同归档跳转用的那份镜像），挨个过一遍在跑的会话不必摸鼠标。
  // 侧栏收起时镜像为空，不动。终端里让位给 shell 自己的 Alt 组合键；到头不循环。
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (settingsOpenRef.current) return;
      if (!e.altKey || e.ctrlKey || e.metaKey || e.shiftKey || imeComposing(e)) return;
      if (e.key !== "ArrowUp" && e.key !== "ArrowDown") return;
      if (document.activeElement?.closest(".managed-terminal")) return;
      const order = sidebarOrderRef.current;
      const at = order.indexOf(activeSessionRef.current);
      if (at < 0) return;
      const next = order[at + (e.key === "ArrowUp" ? -1 : 1)];
      e.preventDefault();
      if (next === undefined) return;
      // 用户主动换会话：新建页 / 管理页让位，不然主区还盖着、换了也看不见。
      leavePages();
      resetTo(next);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  // eslint-disable-next-line react-hooks/exhaustive-deps -- leavePages 来自 useMainPages 的 useCallback([])，其余是 ref，引用稳定
  }, [resetTo]);
  // Alt/Option+Shift+↓ 跳到下一个待批准、提问或出错的会话（二期 #5，leader 定：按侧栏顺序、
  // 循环、不另起视图）。贴纸下线后没有「等待中」聚合入口，多开时挨个点侧栏找谁在等太慢。
  // 侧栏收起时镜像为空，退回后端同一列表现查（默认手动排序，与侧栏没调过排序时一致）。
  // 终端里让位给 shell 的 Alt 组合键，同 Alt+↑/↓。
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (settingsOpenRef.current) return;
      if (!e.altKey || !e.shiftKey || e.ctrlKey || e.metaKey || imeComposing(e) || e.key !== "ArrowDown") return;
      if (document.activeElement?.closest(".managed-terminal")) return;
      e.preventDefault();
      const go = (next: number | null) => {
        if (next == null) {
          setCopyNotice({ text: tRef.current.chat.noPendingSession });
          return;
        }
        leavePages();
        resetTo(next);
      };
      const order = sidebarOrderRef.current;
      if (order.length > 0) {
        const attention = sidebarAttentionRef.current;
        go(nextAttentionSession(order, (id) => attention.has(id), activeSessionRef.current));
        return;
      }
      getLiveSessionsPage("all", null, null, 200)
        .then((page) => {
          const needs = new Set(page.items
            .filter((row) => attentionTone(liveSessionTone(row)))
            .map((row) => row.session.id));
          go(nextAttentionSession(page.items.map((row) => row.session.id), (id) => needs.has(id), activeSessionRef.current));
        })
        .catch(() => {});
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  // eslint-disable-next-line react-hooks/exhaustive-deps -- leavePages / setCopyNotice 引用稳定，其余是 ref
  }, [resetTo]);
}
