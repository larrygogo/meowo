import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { agentBarState, fitAgentBar, setBrowserPaneAgentPaused, type BrowserPaneInfo } from "../../api";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icHand } from "../../icons/glyphs";
import { isWindows } from "../../platform";
import { useTauriEvent } from "../../hooks/useTauriEvent";

/** 胶囊四周给阴影留的透明边（逻辑像素）。视图按「胶囊 + 两边留白」的大小摆。 */
export const AGENT_BAR_PAD = 12;
/** 胶囊定宽（同 styles.css 的 .agent-bar）。报给后端的宽度用这个定值而不是量出来的：视图被窄面板
 *  收窄后量到的是收窄后的宽度，面板再拉宽时胶囊就回不去了。 */
export const AGENT_BAR_WIDTH = 340;

/// 接管了多久（m:ss），每秒走一次；没在接管时不起定时器。
export function usePausedFor(paused: boolean): string {
  const [since, setSince] = useState<number | null>(null);
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!paused) { setSince(null); return; }
    const start = Date.now();
    setSince(start);
    setNow(start);
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [paused]);
  const seconds = since === null ? 0 : Math.max(0, Math.floor((now - since) / 1000));
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
}

/**
 * Agent 操作面板浏览器时浮在网页底部中间的胶囊（照 ego lite 的任务胶囊）：控制中写「谁在操作 ·
 * 哪一步」和「我来接管」，接管后写「你在操作 · 谁已暂停多久」和实心的「交还 <名字>」。
 *
 * 它不在对话窗的 DOM 里：后端为每个页签单独建一个透明的小原生视图叠在网页上（browser_pane.rs 的
 * sync_agent_bar），main.tsx 按视图 label `bpbar-<页签 id>` 渲染这里的 AgentBarRoot。Windows 上
 * Agent 操作期间网页整页锁输入，画进网页的按钮点不动；单独的视图不受影响，网页也伪造不了它。
 * 胶囊固定深色（同 ego lite / Atlas）：叠在任意网页上，深色在浅色和深色网站上都分得出来。
 */
export function AgentBarView({ info, pausedFor, onToggle }: {
  info: BrowserPaneInfo;
  pausedFor: string;
  onToggle: () => void;
}) {
  const t = useT();
  const name = info.agentName || "Agent";
  const paused = !!info.agentPaused;
  const stepOf = info.agentAction && t.chat.browserAgentSteps[info.agentAction.kind];
  const step = stepOf ? stepOf(info.agentAction?.target ?? "") : null;
  const locked = !paused && isWindows();
  const detail = paused ? `${t.chat.browserAgentPausedDetail(name)} · ${pausedFor}` : step ?? (locked ? t.chat.browserAgentActiveDetail : "");
  return (
    <div className={"agent-bar" + (paused ? " is-paused" : "")} role="status" title={locked ? t.chat.browserAgentActiveDetail : undefined}>
      <span className="agent-bar-icon" aria-hidden="true">
        {paused ? <Icon glyph={icHand} size={16} /> : <span className="agent-bar-spin" />}
      </span>
      <span className="agent-bar-text">
        <strong>{paused ? t.chat.browserAgentPaused : info.agentName ? t.chat.browserAgentActiveNamed(info.agentName) : t.chat.browserAgentActive}</strong>
        {/* 第二行没字也占着，胶囊高度不随操作变。 */}
        <span>{detail}</span>
      </span>
      <button type="button" className={paused ? "is-resume" : undefined} onClick={onToggle}>
        {paused ? t.chat.browserAgentResume(name) : t.chat.browserAgentTakeOver}
      </button>
    </div>
  );
}

/** 胶囊视图的根：取状态、跟事件、量好大小报给后端摆位。 */
export function AgentBarRoot({ id }: { id: number }) {
  const [info, setInfo] = useState<BrowserPaneInfo | null>(null);
  const hostRef = useRef<HTMLDivElement | null>(null);
  const pausedFor = usePausedFor(!!info?.agentPaused);
  // 状态到了才渲染出胶囊，量尺寸的 effect 要在那时再跑一次。
  const ready = info !== null;

  useEffect(() => {
    document.documentElement.classList.add("agent-bar-host");
    void agentBarState(id).then(setInfo).catch(() => {});
  }, [id]);
  useTauriEvent<BrowserPaneInfo>("browser-pane-state", ({ payload }) => {
    if (payload.id === id) setInfo(payload);
  });

  // 宽度是定值，高度量出来（跟着界面字号走），报给后端按它居中摆。
  useLayoutEffect(() => {
    const el = hostRef.current?.firstElementChild as HTMLElement | null;
    if (!el) return;
    let last = "";
    const report = () => {
      const width = AGENT_BAR_WIDTH + AGENT_BAR_PAD * 2;
      const height = Math.ceil(el.offsetHeight) + AGENT_BAR_PAD * 2;
      const key = `${width}x${height}`;
      if (key === last) return;
      last = key;
      void fitAgentBar(id, width, height).catch(() => {});
    };
    report();
    const observer = new ResizeObserver(report);
    observer.observe(el);
    return () => observer.disconnect();
  }, [id, ready]);

  if (!info) return null;
  return (
    <div ref={hostRef} className="agent-bar-stage">
      <AgentBarView info={info} pausedFor={pausedFor}
        onToggle={() => {
          const resuming = info.agentPaused;
          void setBrowserPaneAgentPaused(id, !resuming).then(() => {
            if (resuming) window.dispatchEvent(new CustomEvent("meowo-browser-handed-back", { detail: { paneId: id } }));
          }).catch(() => {});
        }} />
    </div>
  );
}
