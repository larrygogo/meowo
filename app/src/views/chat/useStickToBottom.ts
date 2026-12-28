/// 对话滚动区的「跟着最新消息」：吸底判定、各种内容变化时钉回底部、触摸/内层滚动让路、
/// 切去终端再回来的阅读位置恢复、「回到最新」悬浮钮与它的未读数。
///
/// 为什么单独成 hook（对照 Kimi 的 ChatPane 把这件事收在一个 composable 里，返回
/// following / showJump / onScroll / pinScroll / jumpToBottom）：此前这些规则以十来处 effect
/// 和 ref 散在 ChatWindow 各段，改一处常漏另一处——手机上的滚动抽搐就是「内容自己长高」
/// 这条路没人管。规则全在这里；ChatWindow 只在自己也要动滚动位置的地方（加载更早的保位、
/// 审批卡的底部留白）读写返回的 ref。

import { useCallback, useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import { NO_SESSION_SCOPE, useSessionReset, type SessionScope } from "./sessionScope";
import type { ChatItem } from "../../api";
import { anchorAtEnd, anchorFrom, unseenSince, type UnseenAnchor, type UnseenKind, type UnseenView } from "./unseen";

/** 距底 ≤64px 时隐藏「回到最新」，已在跟随时也容许这点布局变化。 */
export const FOLLOW_PX = 64;
/** 前插历史后只给原本贴底的人放宽误差，避免补高度差后意外断掉跟随。 */
const ANCHOR_PX = 160;

// Chromium 实测：每次上翻 20px，scroll 若按 64px 重新开启跟随，运行条下一帧就会把人拉回底部。
// 已经上翻的人要真正滚到底才恢复跟随。scrollTop 有小数，另外两个高度是整数，容许不足 1px 的误差。
export function bottomState(el: HTMLElement, following: boolean, afterPrepend = false) {
  const gap = el.scrollHeight - el.clientHeight - el.scrollTop;
  const near = gap <= (afterPrepend && following ? ANCHOR_PX : FOLLOW_PX);
  return { near, follow: gap < 1 || (following && near) };
}

/** 这一层自己有没有纵向滚动条（可滚 = overflow-y 允许 + 确有内容余量）。
 *  Kimi 的嵌套滚动判据同款：scrollHeight<=clientHeight+1 的盒子根本不接管滚动。 */
function scrollsOwnY(node: Element): boolean {
  if (node.scrollHeight <= node.clientHeight + 1) return false;
  return /(auto|scroll)/.test(getComputedStyle(node).overflowY);
}

/** 滚轮这一下该不该由内层容器消化：从落点往上找第一个能滚的盒子，它在自己方向的
 *  边缘之前都归它管（长日志、diff 表读到一半被主区拽走，是最常见的一类打断）。 */
function innerScrollOwns(root: HTMLElement, target: Element, deltaY: number): boolean {
  for (let node: Element | null = target; node && node !== root; node = node.parentElement) {
    if (!scrollsOwnY(node)) continue;
    const max = node.scrollHeight - node.clientHeight;
    return deltaY > 0 ? node.scrollTop < max - 1 : node.scrollTop > 0;
  }
  return false;
}

/** 落点到主区之间有没有设了 overscroll-behavior-y: contain/none 的滚动盒（如 .chat-compact-summary）：
 *  有的话它滚到边以后滚轮不会传给主区，主区这一下根本不动。 */
function chainBlocked(root: HTMLElement, target: Element): boolean {
  for (let node: Element | null = target; node && node !== root; node = node.parentElement) {
    if (scrollsOwnY(node) && /(contain|none)/.test(getComputedStyle(node).overscrollBehaviorY)) return true;
  }
  return false;
}

// 程序化吸底一律瞬移（临时关掉 smooth）：`.chat-scroll` 的平滑滚动是动画，动画途中
// 浏览器持续派发 scroll 事件——一条长消息到达时，从旧位置滚向新底部的中途距离远大于
// onScroll 的 FOLLOW_PX（64px）阈值，followRef 被误置 false，吸底从此断掉（此坑首帧定位早就堵过，
// 但只堵了首帧；后续每一批 delta 的吸底都在裸奔）。smooth 留给用户主动的滚动。
export function stickToBottom(el: HTMLElement) {
  const behavior = el.style.scrollBehavior;
  el.style.scrollBehavior = "auto";
  el.scrollTop = el.scrollHeight;
  el.style.scrollBehavior = behavior;
}

/// 「回到最新」未读数的计数口径：只数人能认出来的一条消息——用户发言、agent 正文、回合报错。
/// 工具调用/结果、思考块在屏幕上被折成一行「已运行 N 条命令」，按条数算会让徽章一跳几十，
/// 和眼前看到的对不上（用户反馈数字不准）；流式 delta 是同一条正文的碎片，也不算。
/// 连着的几段 agent 正文合算一条回复，见 unseen.ts 的 countUnseen。
export function unseenKind(item: ChatItem): UnseenKind | null {
  if (item.type === "user_text") return "user";
  if (item.type === "assistant_text") return "agent";
  if (item.type === "turn_error") return "error";
  return null;
}

export function countsAsUnseen(item: ChatItem): boolean {
  return unseenKind(item) !== null;
}

/** 停到新消息分隔线时，线上方留的空（见 revealAt）。 */
const REVEAL_GAP_PX = 12;

/** 派发到滚动区上：关掉自动跟随（见下面的监听）。 */
export const RELEASE_FOLLOW_EVENT = "chat-release-follow";

export function useStickToBottom<T>({ scrollRef, visible, view, scope = NO_SESSION_SCOPE, sessionId }: {
  scrollRef: RefObject<HTMLElement | null>;
  /** 对话视图在显示（终端视图时滚动区是 display:none）。 */
  visible: boolean;
  /** 时间线（终端会话是 ChatItem，对话会话是日志条目）：吸底看 items 换没换、空不空；未读数按 kind 数回复（unseen.ts）。 */
  view: UnseenView<T>;
  /** 会话级状态的归零登记处：传了就由 scope.reset() 调 resetForSession（ChatWindow）；不传由调用方自己按会话调（对话会话页）。 */
  scope?: SessionScope;
  /** 可选会话 id：传入时按会话缓存阅读位置，切走再切回（含非 claim 切换）可保留各自位置。 */
  sessionId?: number;
}) {
  const followRef = useRef(true);
  // 手指按在滚动区上（含松手后的惯性滑动）期间为 true：自动吸底一律让路。人在滚的时候
  // 程序再写 scrollTop，就是跟手指抢位置——手机上表现为滚动条一下下抽（用户实拍）。
  const touchingRef = useRef(false);
  // 悬浮钮仍按距离显隐，避免轻滚几像素就插入一个占高度的按钮。
  const [atBottom, setAtBottom] = useState(true);
  // 悬浮钮未读徽章的起点：脱离底部那一刻读到的最后一条（null = 正贴底/无须计数）。记位置不记总数：
  // 前插的「加载更早」、接续会话的前序段落在它前面，不会被算成未读，调用方不用再各自补偿（对话会话页曾漏补，徽章越翻越大）。
  const awayRef = useRef<UnseenAnchor | null>(null);
  const timelineItems = view.items;
  // 7C-7：切去终端再切回来，阅读位置此前一律丢失——真正的原因是 hidden 的 display:none
  // 让浏览器把 scrollTop 清零。容器还是同一个，离开前把位置和 follow 态记下来，回来原样
  // 放回去；本来就吸着底的照旧吸底。
  const savedScrollRef = useRef<{ top: number; follow: boolean } | null>(null);
  // 按会话缓存阅读位置（终端/对话来回切、非 claim 切会话再切回都保留各自滚动位置）。
  const savedBySessionRef = useRef<Map<number, { top: number; follow: boolean }>>(new Map());
  const sessionIdRef = useRef(sessionId);
  sessionIdRef.current = sessionId;
  const pendingRestoreSessionRef = useRef<number | undefined>(undefined);
  // 最后一次「可见状态下」的滚动位置，由 onScroll 持续写入（见那里的理由）。
  const lastScrollTopRef = useRef(0);
  // 时间线的实时镜像：只挂载一次的滚轮监听里读得到当前值。
  const viewRef = useRef(view);
  viewRef.current = view;
  const leaveBottom = useCallback(() => {
    if (awayRef.current === null) awayRef.current = anchorAtEnd(viewRef.current);
  }, []);

  const onScroll = useCallback(() => {
    const el = scrollRef.current;
    if (!el || el.hidden) return;
    // 键盘和触摸上翻没有 wheel 事件，也要及时暂停跟随。切去终端后 scrollTop 会清零，只记可见时的位置。
    const goingUp = el.scrollTop < lastScrollTopRef.current;
    const { near, follow } = bottomState(el, followRef.current && !goingUp);
    lastScrollTopRef.current = el.scrollTop;
    setAtBottom(near);
    followRef.current = follow;
    if (follow) awayRef.current = null;
    else leaveBottom();
  }, [scrollRef, leaveBottom]);

  // 「回到最新」占着文档流的高度。等量滚回原位时，按钮收起后才真正到底，
  // scrollTop 没变，浏览器不会再派发 scroll（Chromium 实测还差 28px）。
  useLayoutEffect(() => {
    if (atBottom && !followRef.current) onScroll();
  }, [atBottom, onScroll]);

  // compose 进入文档流后不再浮在滚动区上：textarea 变高、审批卡出现/消失都会改变
  // .chat-scroll 的视口高度。用户停在底部时 scrollTop 不变、视口变矮，尾条消息会
  // 视觉上移——这里在滚动容器尺寸变化时把已吸底的用户重新钉回底部（反向变矮时
  // 浏览器会自动钳住 scrollTop，无需处理）；用户已上翻则不打扰。
  useEffect(() => {
    const el = scrollRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => {
      // hidden（终端视图）时 display:none，scrollHeight 恒 0，不能拿它改写滚动位置。
      if (el.hidden || !followRef.current || touchingRef.current) return;
      // 走 stickToBottom 瞬移：裸写会被 .chat-scroll 的 smooth 动画化，动画途中的 scroll 事件把
      // followRef 判成脱底（UI 优化 c1，s3/s4 实测长会话停在 437/1395）。
      stickToBottom(el);
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, [scrollRef]);

  // 内容自己长高（折叠块开合、代码高亮、图片加载、运行条换行）不经过 items 变化，
  // 下方 [timelineItems] 的吸底接不到：要等下一次轮询才一把拽到底，看上去就是抽搐。
  // 监听滚动区子树变化与图片 load，在下一帧绘制前钉回底部（rAF 合并同一帧的多次变化）。
  // 触摸期间不动；松手后等惯性滑动停稳（一段时间没有 scroll）再按真实位置重算是否吸底。
  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    let frame = 0;
    let release = 0;
    const pin = () => {
      frame = 0;
      if (el.hidden || !followRef.current || touchingRef.current) return;
      stickToBottom(el);
    };
    // 顶层条目自己的尺寸变化也要接：条目是 content-visibility:auto，屏外先按 60px 占位，
    // 滚到底后底部几条才真正排版、长回实高——这不改 DOM、也不改滚动区自身尺寸，上面两个
    // 观察者都收不到，进会话就停在半截（用户实拍「每次打开不在最新」）。对照 Kimi 的
    // useStickToBottom：ResizeObserver 盯内容本身，跟随中长高就钉回去。回调在布局后、
    // 绘制前执行，直接钉，不等下一帧，免得先闪一帧半截。
    const sizes = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(() => {
      if (el.hidden || !followRef.current || touchingRef.current) return;
      stickToBottom(el);
    });
    const observed = new Set<Element>();
    const syncObserved = () => {
      if (!sizes) return;
      const now = new Set(Array.from(el.children));
      for (const child of observed) if (!now.has(child)) { sizes.unobserve(child); observed.delete(child); }
      for (const child of now) if (!observed.has(child)) { sizes.observe(child); observed.add(child); }
    };
    syncObserved();
    const schedule = () => {
      if (!frame) frame = requestAnimationFrame(() => { syncObserved(); pin(); });
    };
    const mutations = typeof MutationObserver === "undefined" ? null : new MutationObserver(schedule);
    mutations?.observe(el, { childList: true, subtree: true, characterData: true });
    const settle = () => {
      window.clearTimeout(release);
      release = window.setTimeout(() => {
        release = 0;
        touchingRef.current = false;
        onScroll();
      }, 180);
    };
    const onTouchStart = () => {
      window.clearTimeout(release);
      release = 0;
      touchingRef.current = true;
      lastScrollTopRef.current = el.scrollTop;
    };
    const onScrollWhileTouching = () => { if (touchingRef.current && release) settle(); };
    const onTouchEnd = () => settle();
    el.addEventListener("load", schedule, true);
    el.addEventListener("touchstart", onTouchStart, { passive: true });
    el.addEventListener("touchend", onTouchEnd, { passive: true });
    el.addEventListener("touchcancel", onTouchEnd, { passive: true });
    el.addEventListener("scroll", onScrollWhileTouching, { passive: true });
    return () => {
      mutations?.disconnect();
      sizes?.disconnect();
      cancelAnimationFrame(frame);
      window.clearTimeout(release);
      el.removeEventListener("load", schedule, true);
      el.removeEventListener("touchstart", onTouchStart);
      el.removeEventListener("touchend", onTouchEnd);
      el.removeEventListener("touchcancel", onTouchEnd);
      el.removeEventListener("scroll", onScrollWhileTouching);
    };
  }, [scrollRef, onScroll]);

  // 新消息到达 / 视图切换：离开对话视图时记下位置，回来时放回；平时吸着底就钉回底部。
  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (!visible) {
      // 这里已经是 hidden 之后，el.scrollTop 恒 0——取 onScroll 记下的那一份。
      const snapshot = { top: lastScrollTopRef.current, follow: followRef.current };
      savedScrollRef.current = snapshot;
      if (sessionIdRef.current !== undefined) savedBySessionRef.current.set(sessionIdRef.current, snapshot);
      return;
    }
    if (!el) return;
    if (pendingRestoreSessionRef.current !== undefined && pendingRestoreSessionRef.current === sessionIdRef.current && timelineItems.length > 0) {
      const cached = savedBySessionRef.current.get(pendingRestoreSessionRef.current);
      pendingRestoreSessionRef.current = undefined;
      if (cached && !cached.follow) {
        followRef.current = false;
        const behavior = el.style.scrollBehavior;
        el.style.scrollBehavior = "auto";
        el.scrollTop = Math.min(cached.top, Math.max(0, el.scrollHeight - el.clientHeight));
        el.style.scrollBehavior = behavior;
        lastScrollTopRef.current = el.scrollTop;
        setAtBottom(bottomState(el, false).near);
        return;
      }
    }
    const saved = savedScrollRef.current;
    if (saved) {
      savedScrollRef.current = null;
      followRef.current = saved.follow;
      if (!saved.follow) {
        const behavior = el.style.scrollBehavior;
        el.style.scrollBehavior = "auto";
        el.scrollTop = saved.top;
        el.style.scrollBehavior = behavior;
        lastScrollTopRef.current = saved.top;
        setAtBottom(bottomState(el, false).near);
        return;
      }
      setAtBottom(true);
    }
    if (touchingRef.current) return;
    if (!followRef.current) {
      // 自动跟随关着（比如滚轮刚落在内层容器上）时来了新内容：主区没有滚动事件，「在不在底部」
      // 得在这里重量一次。不量的话内容已经长出视口，「回到最新」却不出现，新消息悄悄堆在下面。
      setAtBottom(bottomState(el, false).near);
      return;
    }
    if (timelineItems.length === 0) return;
    stickToBottom(el);
  }, [timelineItems, visible, scrollRef]);

  // 主区可上翻时，向上滚轮要立即关掉自动跟随：浏览器先改滚动位置、稍后派发 scroll，运行中的新内容若赶在
  // scroll 前到达，就会趁 followRef 仍为 true 再钉回底部，之后的 scroll 又只看见自己在底部（会话 #3591 的
  // 最小时序复现：上翻到 480，新内容到达后被改成 1100）。不能等 onScroll 才释放。
  // 滚轮落在能自己滚的子容器上（长日志的 pre、diff 表）时同样关掉：这一发是子容器在读它自己的内容，
  // 下一批 delta 到达时的吸底会把人正在看的那几行拽走。此刻主区还在底部，「回到最新」不该冒出来；
  // 等真有新内容把底部推出视口，上面的 layout effect 会重量并让它出现。未读数从这一刻的消息数算起。
  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const onWheelCapture = (event: WheelEvent) => {
      // Ctrl/⌘+滚轮是调字号（ChatTextZoom 在同一个滚动区上 preventDefault），页面不滚、也没有 scroll
      // 事件能把跟随改回来；在这里关掉跟随，贴底时放大字号后内容长高就不再吸底，底部被推出屏幕。
      if (event.ctrlKey || event.metaKey) return;
      const target = event.target;
      if (!(target instanceof Element)) return;
      // 落在 contain 的内层滚动盒上且它已到边：主区不会动，同样不能关跟随（理由同上）。
      const mainUpward = event.deltaY < 0 && el.scrollTop > 0 && !(target !== el && chainBlocked(el, target));
      const inner = target !== el && innerScrollOwns(el, target, event.deltaY);
      if (!mainUpward && !inner) return;
      followRef.current = false;
      leaveBottom();
    };
    el.addEventListener("wheel", onWheelCapture, { passive: true });
    return () => el.removeEventListener("wheel", onWheelCapture);
  }, [scrollRef, leaveBottom]);

  // 对话里有地方要把人带到上面某处（回复末尾的检查行跳回那条命令）：先关掉自动跟随，
  // 不然展开折叠引起的尺寸变化会触发吸底，把刚滚上去的视口又钉回底部（做空第一轮实测）。
  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const release = () => {
      followRef.current = false;
      leaveBottom();
    };
    el.addEventListener(RELEASE_FOLLOW_EVENT, release);
    return () => el.removeEventListener(RELEASE_FOLLOW_EVENT, release);
  }, [scrollRef, leaveBottom]);

  // 上翻后回到底部的唯一出口（此前只能手动滚回去，新消息静默追加在视口外）。
  const jumpToLatest = () => {
    const el = scrollRef.current;
    if (!el) return;
    followRef.current = true;
    awayRef.current = null; // 跳底 = 已读，未读计数清零
    setAtBottom(true);
    stickToBottom(el);
  };
  /// 换会话：旧会话的阅读位置、未读快照对新 transcript 无意义（7C-7 的恢复只跨视图，不跨会话）。
  /// 引用必须稳定：对话会话页把它放进 effect 依赖（[sessionId, resetForSession]），原先每次渲染都是新函数，
  /// 每次渲染都重置一次、重新打开跟随，往上一滚（「回到最新」冒出来引起重渲染）就被钉回底部
  ///（2026-12-04 用户：对话模式下一滚动就马上回到末尾）。只动 ref 和 setState，用 useCallback 固定。
  const resetForSession = useCallback(() => {
    if (sessionIdRef.current !== undefined) {
      savedBySessionRef.current.set(sessionIdRef.current, { top: lastScrollTopRef.current, follow: followRef.current });
      pendingRestoreSessionRef.current = sessionIdRef.current;
    }
    awayRef.current = null;
    followRef.current = true;
    savedScrollRef.current = null;
    lastScrollTopRef.current = 0;
    // 「回到最新」也一起收掉：新会话不足一屏时不会有滚动事件来纠正它，旧会话留下的钮会一直挂着。
    setAtBottom(true);
  }, []);
  useEffect(() => {
    const prev = sessionIdRef.current;
    if (prev !== undefined && sessionId !== undefined && prev !== sessionId) {
      savedBySessionRef.current.set(prev, { top: lastScrollTopRef.current, follow: followRef.current });
      pendingRestoreSessionRef.current = sessionId;
    }
    sessionIdRef.current = sessionId;
  }, [sessionId]);
  useSessionReset(scope, resetForSession);
  /// 回到会话时停在第一条没看的消息（新消息分隔线，见 newRows.tsx）：只把原本跟着最新消息的人带到线上，
  /// 已经上翻在看别处的不动。线离底部不到 FOLLOW_PX（新内容一屏放得下）就照旧停在底部，线在屏上看得见。
  /// 带过去之后就是「脱离底部」：「回到最新」出现，未读数从线下第一条（fromId）数起。
  const revealAt = useCallback((marker: HTMLElement, fromId: string) => {
    const el = scrollRef.current;
    if (!el || el.hidden || !followRef.current || touchingRef.current) return;
    // 线上方留一点空，不贴着视口顶边。
    const place = () => Math.max(0, Math.min(
      marker.getBoundingClientRect().top - el.getBoundingClientRect().top + el.scrollTop - REVEAL_GAP_PX,
      el.scrollHeight - el.clientHeight,
    ));
    const top = place();
    if (el.scrollHeight - el.clientHeight - top <= FOLLOW_PX) return;
    const jump = (to: number) => {
      const behavior = el.style.scrollBehavior;
      el.style.scrollBehavior = "auto";
      el.scrollTop = to;
      el.style.scrollBehavior = behavior;
      lastScrollTopRef.current = to;
    };
    followRef.current = false;
    awayRef.current = anchorFrom(viewRef.current, fromId);
    setAtBottom(false);
    jump(top);
    // 屏外条目先按 60px 占位（content-visibility:auto），滚过去才长回实高，线会被挤开：下一帧按实际位置再校一次。
    requestAnimationFrame(() => {
      if (followRef.current || touchingRef.current) return;
      const again = place();
      if (Math.abs(again - el.scrollTop) > 1) jump(again);
    });
  }, [scrollRef]);
  // 「回到最新」悬浮钮的未读数：脱离底部时读到的那条之后有几条回复（口径见 unseen.ts）。
  const unseenCount = !atBottom && awayRef.current !== null ? unseenSince(view, awayRef.current) : 0;

  return { followRef, touchingRef, atBottom, setAtBottom, onScroll, jumpToLatest, resetForSession, revealAt, unseenCount };
}
