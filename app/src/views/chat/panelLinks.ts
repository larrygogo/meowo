// 自动预览只接本机地址，其他网址由用户在菜单里明确选择。
let handler: ((url: string) => void) | null = null;

export function setPanelLinkHandler(next: ((url: string) => void) | null): void {
  handler = next;
}

export function getPanelLinkHandler() {
  return handler;
}

/** 卡片里的地址会跨设备、随历史回放。只接受完整的网页地址，过滤能隐藏实际主机名的账号前缀。 */
export function safeLink(href: string): string | null {
  try {
    const url = new URL(href);
    if (url.username || url.password) return null;
    return url.protocol === "http:" || url.protocol === "https:" ? url.href : null;
  } catch {
    return null;
  }
}

export function isLocalDevUrl(href: string): boolean {
  try {
    const url = new URL(href);
    if (url.protocol !== "http:" && url.protocol !== "https:") return false;
    const host = url.hostname;
    return host === "localhost" || host === "0.0.0.0" || host === "[::1]" || /^127\.\d+\.\d+\.\d+$/.test(host);
  } catch {
    return false;
  }
}

/** 能在面板里打开就打开并返回 true；否则返回 false，调用方自己走系统浏览器。 */
export function openInPanel(href: string): boolean {
  if (!handler || !isLocalDevUrl(href)) return false;
  handler(href);
  return true;
}
