import { useEffect, useLayoutEffect, useRef, useState, type MouseEvent, type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { openLink } from "../../api";
import { useDismissable } from "../../hooks/useDismissable";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { Icon } from "../../icons/Icon";
import { icExternal } from "../../icons/glyphs.scm";
import { icGlobe } from "../../icons/glyphs";
import { getPanelLinkHandler } from "./panelLinks";
import { openPhonePreview } from "./phonePreview";
import "./linkPreview.css";

export function useLinkPreview(href: string, setFailed: (error: string | null) => void) {
  const t = useT();
  const [anchor, setAnchor] = useState<HTMLElement | null>(null);
  const card = useRef<HTMLDivElement>(null);
  const timer = useRef<number | undefined>(undefined);
  const cancel = () => window.clearTimeout(timer.current);
  useEffect(() => () => window.clearTimeout(timer.current), [href]);
  function close() {
    cancel();
    setAnchor(null);
  }
  function leave() {
    cancel();
    // 留出跨过链接和浮卡间隙的时间。
    timer.current = window.setTimeout(close, 200);
  }
  useDismissable(card, {
    open: !!anchor, onClose: close, closeOnScroll: true, closeOnBlur: true, closeOnResize: true,
    escFocusReturn: () => card.current?.contains(document.activeElement) ? anchor : null,
  });
  useLayoutEffect(() => {
    const el = card.current;
    if (!anchor || !el) return;
    const rect = anchor.getBoundingClientRect();
    el.style.left = Math.max(8, Math.min(rect.left, window.innerWidth - el.offsetWidth - 8)) + "px";
    el.style.top = (rect.bottom + el.offsetHeight + 12 <= window.innerHeight
      ? rect.bottom + 6 : Math.max(6, rect.top - el.offsetHeight - 6)) + "px";
  }, [anchor, href]);
  function open(external = false) {
    close();
    setFailed(null);
    const panel = getPanelLinkHandler();
    if (!external && panel) return panel(href);
    const preview = external ? null : openPhonePreview(href, t.chat.previewOpening);
    void (preview ?? openLink(href)).catch((e) => setFailed(formatBackendError(e, t.locale)));
  }
  const events = {
    onMouseEnter(event: MouseEvent<HTMLElement>) {
      cancel();
      const target = event.currentTarget;
      if (getPanelLinkHandler() && !event.buttons) timer.current = window.setTimeout(() => setAnchor(target), 260);
    },
    onMouseLeave: leave,
    onKeyDown(event: KeyboardEvent<HTMLElement>) {
      if (event.key === "Enter" && event.altKey) {
        event.preventDefault();
        open(true);
      }
    },
  };
  const preview = anchor && createPortal(
    <div className="chat-link-preview" ref={card} onMouseEnter={cancel} onMouseLeave={leave}>
      <Icon glyph={icGlobe} size={14} />
      <span dir="ltr" title={href}>{href.replace(/^https:\/\//i, "")}</span>
      <button type="button" onClick={() => open(true)}>
        <Icon glyph={icExternal} size={14} />{t.chat.browserOpenExternal}
      </button>
    </div>, document.body,
  );
  return { events, open, preview };
}
