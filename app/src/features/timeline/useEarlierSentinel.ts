import { useEffect, useRef, type RefObject } from "react";
import { FOLLOW_PX } from "../../views/chat/useStickToBottom";

const PREFETCH_PX = 200;

/** 对话日志和终端历史共用。首读、翻页和出错期间停用，失败后由用户手动重试。 */
export function useEarlierSentinel({
  scrollRef, followRef, enabled, loadEarlier,
}: {
  scrollRef: RefObject<HTMLElement | null>;
  followRef: RefObject<boolean>;
  enabled: boolean;
  loadEarlier: () => Promise<void>;
}) {
  const sentinelRef = useRef<HTMLDivElement>(null);
  // 前插时要合并最新的消息，不能用创建观察者那一帧的列表。
  const loadRef = useRef(loadEarlier);
  loadRef.current = loadEarlier;

  useEffect(() => {
    const root = scrollRef.current;
    const node = sentinelRef.current;
    if (!enabled || !root || !node || typeof IntersectionObserver !== "function") return;

    // 命令折叠后首屏可能只溢出几十像素。贴底时哨兵已在预加载范围内，
    // 上翻到顶也不会再次相交，所以在范围内滚动时还要复查跟随状态。
    let nearTop = false;
    let pending = false;
    const tryLoad = () => {
      if (!nearTop || pending || root.hidden) return;
      // 溢出不超过吸底阈值时，滚到顶也离不开底部，与不足一屏一样直接补。
      if (followRef.current && root.scrollHeight - root.clientHeight > FOLLOW_PX) return;
      // 同一帧的相交和滚动可能都早于 loadingEarlier 的渲染。
      pending = true;
      void loadRef.current().finally(() => { pending = false; });
    };
    const observer = new IntersectionObserver((entries) => {
      nearTop = entries[entries.length - 1].isIntersecting;
      tryLoad();
    }, { root, rootMargin: `${PREFETCH_PX}px 0px 0px 0px` });
    observer.observe(node);
    root.addEventListener("scroll", tryLoad, { passive: true });
    return () => {
      observer.disconnect();
      root.removeEventListener("scroll", tryLoad);
    };
  }, [enabled, scrollRef, followRef]);

  return sentinelRef;
}
