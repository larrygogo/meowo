/**
 * 侧栏会话列表「只看某家 Agent」的筛选（对话里 `/resume` 打开）。侧栏收起时组件是卸载的，
 * 请求先记在这里，侧栏挂上时取走；已挂着的侧栏靠事件跟上。
 */
export type SidebarAgentFilter = { provider: string; name: string };

const EVENT = "meowo:sidebar-agent-filter";
let pending: SidebarAgentFilter | null = null;

export function requestSidebarAgentFilter(filter: SidebarAgentFilter): void {
  pending = filter;
  window.dispatchEvent(new CustomEvent<SidebarAgentFilter>(EVENT, { detail: filter }));
}

/** 取走还没被侧栏接收的请求（侧栏挂载时调一次）。 */
export function takePendingSidebarAgentFilter(): SidebarAgentFilter | null {
  const next = pending;
  pending = null;
  return next;
}

export function onSidebarAgentFilter(listener: (filter: SidebarAgentFilter) => void): () => void {
  const handle = (event: Event) => {
    pending = null;
    listener((event as CustomEvent<SidebarAgentFilter>).detail);
  };
  window.addEventListener(EVENT, handle);
  return () => window.removeEventListener(EVENT, handle);
}
