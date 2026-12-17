import { useEffect, useState } from "react";
import { remoteUi } from "../../remoteMode";

/** 媒体查询是否命中（随窗口缩放更新）。测试环境没有 matchMedia 时按不命中。 */
export function useMediaQuery(query: string): boolean {
  const [matches, setMatches] = useState(() => typeof window.matchMedia === "function" && window.matchMedia(query).matches);
  useEffect(() => {
    if (typeof window.matchMedia !== "function") return;
    const list = window.matchMedia(query);
    const update = () => setMatches(list.matches);
    update();
    list.addEventListener?.("change", update);
    return () => list.removeEventListener?.("change", update);
  }, [query]);
  return matches;
}

export const REMOTE_PHONE_QUERY = "(max-width: 880px)";

/** 远程页是否处于手机/紧凑视口（≤880px，与 useSidebarLayout.narrow 一致）。
 *  - 桌面客户端（!remoteUi()）恒 false；
 *  - 电脑浏览器开远程页（>880px）返回 false，保留桌面式下拉/内联新建页/就地展开，不弹满屏手机 BottomSheet；
 *  - jsdom 测试环境没有 matchMedia 时按 true 走，保持既有手机单测语义不变。 */
export function useRemotePhone(): boolean {
  const compact = useMediaQuery(REMOTE_PHONE_QUERY);
  if (!remoteUi()) return false;
  return typeof window.matchMedia !== "function" ? true : compact;
}
