// 卡片区（审批/提问卡浮在输入框上方）的尺寸回写：两种会话的主区域共用。
// 7C-2：overlay 的卡片从锚点向上溢出，盖住 transcript 末尾约 500px——零位移的代价
// 本来「可接受」，但计划审批时刚写完的计划正文正好落在这一段，滚到底也露不出来。
// 把卡片实高回写成 --chat-overlay-h，喂给滚动内容末尾的占位块（.chat-overlay-spacer）：
// 文档流不动（overlay 仍 height:0），滚动区却多出一段可滚空白，被盖住的内容能滚出卡片上缘。
// 占位块不能换回 padding-bottom：padding 是滚动区的最小高度，flex:1 压不到它以下，矮窗/手机
// 键盘态下 dock 被挤、输入框掉出窗口（UI 优化 c2/m2：620×480 输入 14 行时 composer 落在
// 377–489，SE 键盘态 341–449/376，Playwright layout.js 实测）。
// 同时回写 --chat-overlay-room = 卡片能占的高度（锚点到滚动区上沿，即标题栏之下、composer
// 之上那一段，多卡并存时均分），卡片按它限高、超出卡内滚动。它只取决于 dock 与窗口，
// 不随卡高变，回写不会自激。
// 卡片高度随正文/按钮变，所以观察每张卡（ResizeObserver）+ 卡片增删（MutationObserver）；
// 区域高度随窗口、键盘、composer 变，所以也观察滚动区和主列本身。

import { useEffect, type RefObject } from "react";
import { stickToBottom } from "./useStickToBottom";

/// 主列（标题栏 + 消息区 + 输入区）矮于这个高度（按 100% 缩放计）算「矮窗」，卡片走紧凑排法。
/// 580 取自实测：620×760、1280×800@100% 主列 712/752 不算矮；620×480 是 432、1280×800@150% 折合 501。
const SHORT_MAIN_HEIGHT = 580;
/// 主列窄于这个宽度（按 100% 缩放计）时输入框的模型、权限按钮只留图标。360 取自实测：620 宽开右侧
/// 面板主列约 300；手机 375、1280×800@150% 开面板折合 368，名字都放得下，不算窄。
const NARROW_MAIN_WIDTH = 360;
/// 主列窄于这个宽度（按 100% 缩放计）时收掉子任务头的类型胶囊。620 宽的窗口主列 604：100% 下放得下，
/// 124% 起折合不到 520，胶囊与描述抢位（做空实测 150% 下胶囊被硬裁一半）。
const SLIM_MAIN_WIDTH = 520;

export function useOverlayMetrics({ overlayRef, scrollRef, followRef, touchingRef }: {
  overlayRef: RefObject<HTMLDivElement | null>;
  scrollRef: RefObject<HTMLElement | null>;
  followRef: { readonly current: boolean };
  touchingRef: { readonly current: boolean };
}) {
  useEffect(() => {
    const el = overlayRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const apply = () => {
      const scroll = scrollRef.current;
      // 变量写在 overlay 的父容器（.chat-main）上而不是滚动区自己：滚动区里的占位块、
      // sticky 的「回到最新」浮钮、卡片自身都要读它，只有共同祖先能同时喂到（7C-2 / 7C-3）。
      const host = el.parentElement;
      if (!scroll || !host) return;
      // 锚点 = overlay 在流中的位置（零高，等于 dock 上沿）；卡片向上溢出到 top。
      const anchor = el.getBoundingClientRect().bottom;
      let top = anchor;
      const cards = Array.from(el.children).filter((child) => child.getBoundingClientRect().height > 0);
      for (const child of cards) top = Math.min(top, child.getBoundingClientRect().top);
      const height = Math.max(0, Math.round(anchor - top));
      host.style.setProperty("--chat-overlay-h", `${height}px`);
      // 可用区上沿：对话视图取滚动区上沿；终端视图滚动区 display:none，取标题栏下沿。
      const bar = host.querySelector(":scope > .chat-bar");
      const ceiling = !scroll.hidden ? scroll.getBoundingClientRect().top : bar ? bar.getBoundingClientRect().bottom : host.getBoundingClientRect().top;
      const room = Math.max(0, Math.floor((anchor - ceiling) / Math.max(1, cards.length)));
      host.style.setProperty("--chat-overlay-room", `${room}px`);
      // 主列矮（620×480、150% 缩放的 1280×800、手机键盘弹出）时挂 data-short：卡片把次要行压成一行、
      // 选项说明并到同一行，高度留给命令与选项（做空审查：这些尺寸下关键内容被挤到折叠线下）。
      // 判据只看主列自身高度与界面缩放——不看卡片、也不看 dock（关卡卡片就在 dock 里，
      // 拿 room 判会和卡高互相牵动，重蹈 dockCardHeight 那次自激闪烁）。
      const ui = parseFloat(getComputedStyle(host).getPropertyValue("--cc-ui")) || 1;
      const mainHeight = host.getBoundingClientRect().height;
      host.toggleAttribute("data-short", mainHeight > 0 && mainHeight < SHORT_MAIN_HEIGHT * ui);
      // 主列窄（620 宽开着右侧面板，只剩约 300px）时挂 data-narrow：输入框里的模型、权限按钮只留图标，
      // 名字进悬停提示——否则被压成「O…」「权…」（做空审查）。同样只看主列自身宽度。
      const mainWidth = host.getBoundingClientRect().width;
      host.toggleAttribute("data-narrow", mainWidth > 0 && mainWidth < NARROW_MAIN_WIDTH * ui);
      // 再宽一档的 data-slim：子任务头里的类型胶囊（general-purpose）让位给描述与状态。
      host.toggleAttribute("data-slim", mainWidth > 0 && mainWidth < SLIM_MAIN_WIDTH * ui);
      // 占位块变高不改变滚动容器自身的 border-box 尺寸，useStickToBottom 的尺寸观察者
      // 不一定接得到——已吸底的用户在这里自己钉回去（走 stickToBottom，裸写会被 smooth 动画化）。
      if (!scroll.hidden && followRef.current && !touchingRef.current) stickToBottom(scroll);
    };
    const sizes = new ResizeObserver(apply);
    const rewatch = () => {
      sizes.disconnect();
      for (const child of Array.from(el.children)) sizes.observe(child);
      if (scrollRef.current) sizes.observe(scrollRef.current);
      if (el.parentElement) sizes.observe(el.parentElement);
      apply();
    };
    const children = new MutationObserver(rewatch);
    children.observe(el, { childList: true });
    rewatch();
    return () => { sizes.disconnect(); children.disconnect(); };
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 来自聊天滚动 hook 的 ref 对象，引用稳定
  }, []);

}
