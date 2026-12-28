"use client";

// 演示 iframe 包装：iframe 内部是固定的设计尺寸（灵动岛 880×600，对话窗 640×780，窄于 880 时侧栏自动收起，字更大；
// 右侧面板 1180×760，对话旁开着改动页签；手机页 390×780，手机远程页的真实布局），
// 外层按容器宽度整体缩放，保证任意屏宽都完整可见、比例不变、光标定位准确。

import { useEffect, useRef, useState } from "react";
import type { Lang } from "@/lib/i18n";

/// 各段演示的设计尺寸。
const SIZE = { island: [880, 600], chat: [640, 780], panel: [1180, 760], mobile: [390, 780] } as const;

/// 窄屏（< 640px）若把 1180/640 宽的演示直接压进 320px，会缩到 0.27× 无法阅读；
/// 这两类改为「点展开」后以可读宽度横向滚动查看。
const HEAVY_ON_MOBILE: ReadonlySet<keyof typeof SIZE> = new Set(["chat", "panel"]);
const MOBILE_MIN_W = { chat: 480, panel: 780 } as const;

const MOBILE_COPY = {
  zh: {
    chatDesc: "对话窗口真实演示（640×780）。小屏下直接缩微会看不清，点下方按钮按可读宽度展开。",
    panelDesc: "对话窗与右侧改动面板演示（1180×760）。小屏下点下方按钮展开，可左右滑动查看 diff 与工具栏。",
    open: "展开交互预览",
    hint: "左右滑动查看完整画面",
    close: "收起",
    titles: {
      island: "Meowo 灵动岛演示",
      chat: "Meowo 对话窗口演示",
      panel: "Meowo 右侧面板演示",
      mobile: "Meowo 手机远程演示",
    },
  },
  en: {
    chatDesc: "Interactive chat window demo (640×780). On small screens, shrinking it makes text unreadable; tap below to open it at a readable width.",
    panelDesc: "Interactive chat and right panel demo (1180×760). Tap below to expand and scroll horizontally to inspect the diff and toolbar.",
    open: "Expand interactive preview",
    hint: "Scroll horizontally to see the full view",
    close: "Collapse",
    titles: {
      island: "Meowo island demo",
      chat: "Meowo chat window demo",
      panel: "Meowo right panel demo",
      mobile: "Meowo phone access demo",
    },
  },
} as const;

/// page：嵌哪段演示。island = 灵动岛（首页与功能页顶部）；chat = 对话窗口（真实 ChatWindow +
/// 假会话）；panel = 对话窗 + 右侧改动面板；mobile = 手机远程页。
/// scene：交给演示页的场景参数（目前只有灵动岛的 "alert"：定格在审批提醒，首页时间线用）。
/// eager：首屏主演示用 "eager" 避免延迟加载白屏，折下保持 "lazy"。
export default function DemoFrame({
  lang,
  page = "island",
  scene,
  eager = false,
}: {
  lang: Lang;
  page?: keyof typeof SIZE;
  scene?: string;
  eager?: boolean;
}) {
  const [dw, dh] = SIZE[page];
  const wrap = useRef<HTMLDivElement>(null);
  const frame = useRef<HTMLIFrameElement>(null);
  const [isNarrow, setIsNarrow] = useState(false);
  const [expanded, setExpanded] = useState(false);
  const t = MOBILE_COPY[lang];
  const heavy = HEAVY_ON_MOBILE.has(page);

  useEffect(() => {
    if (!heavy || typeof window === "undefined") return;
    const mq = window.matchMedia("(max-width: 639px)");
    const sync = () => setIsNarrow(mq.matches);
    sync();
    mq.addEventListener("change", sync);
    return () => mq.removeEventListener("change", sync);
  }, [heavy]);

  const showCollapsed = heavy && isNarrow && !expanded;
  const showExpandedScroll = heavy && isNarrow && expanded;

  useEffect(() => {
    if (showCollapsed) return;
    const w = wrap.current;
    const f = frame.current;
    if (!w || !f) return;
    const apply = () => {
      f.style.transform = `scale(${w.clientWidth / dw})`;
    };
    apply();
    const ro = new ResizeObserver(apply);
    ro.observe(w);
    return () => ro.disconnect();
  }, [dw, showCollapsed, showExpandedScroll]);

  const src = `/demo/embed-${page}.html?lang=${lang}${scene ? `&scene=${scene}` : ""}`;
  const title = t.titles[page];

  if (showCollapsed) {
    return (
      <div className="demo-mobile-card">
        <p>{page === "panel" ? t.panelDesc : t.chatDesc}</p>
        <button type="button" className="btn btn-ghost" onClick={() => setExpanded(true)}>
          {t.open}
        </button>
      </div>
    );
  }

  const inner = (
    <div
      className="hero-demo-wrap"
      ref={wrap}
      style={{
        maxWidth: dw,
        minWidth: showExpandedScroll && (page === "chat" || page === "panel") ? MOBILE_MIN_W[page] : undefined,
        aspectRatio: `${dw} / ${dh}`,
      }}
    >
      <iframe
        ref={frame}
        className="hero-demo-frame"
        style={{ width: dw, height: dh }}
        src={src}
        title={title}
        loading={eager || showExpandedScroll ? "eager" : "lazy"}
        scrolling="no"
        tabIndex={-1}
        aria-hidden="true"
      />
    </div>
  );

  if (showExpandedScroll) {
    return (
      <div className="demo-mobile-scroll">
        <div className="demo-mobile-bar">
          <span>{t.hint}</span>
          <button type="button" className="demo-mobile-close" onClick={() => setExpanded(false)}>
            {t.close}
          </button>
        </div>
        {inner}
      </div>
    );
  }

  return inner;
}
