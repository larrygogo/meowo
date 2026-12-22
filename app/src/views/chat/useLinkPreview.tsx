import { useEffect, useLayoutEffect, useRef, useState, type MouseEvent, type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { openLink } from "../../api";
import { useDismissable } from "../../hooks/useDismissable";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { Icon } from "../../icons/Icon";
import { icGlobe, icExternal } from "../../icons/glyphs";
import { icCopy } from "../../icons/glyphs.chat";
import { ContextMenu } from "../ContextMenu";
import { copyPlainText } from "./clipboard";
import { getPanelLinkHandler } from "./panelLinks";
import { openPhonePreview } from "./phonePreview";
import "./linkPreview.css";

export function useLinkPreview(href: string, setFailed: (error: string | null) => void) {
  const t = useT();
  const [anchor, setAnchor] = useState<HTMLElement | null>(null);
  const [menuAt, setMenuAt] = useState<{ x: number; y: number } | null>(null);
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
    // 预览靠悬停出现，原链接也在卡片外。拦下这次点击会让停留过的链接要点两次。
    swallowOutsideClick: false,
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
      if (!menuAt && getPanelLinkHandler() && !event.buttons) timer.current = window.setTimeout(() => setAnchor(target), 260);
    },
    onMouseLeave: leave,
    onContextMenu(event: MouseEvent<HTMLElement>) {
      if (!getPanelLinkHandler()) return;
      event.preventDefault();
      event.stopPropagation();
      close();
      if (event.clientX === 0 && event.clientY === 0) {
        const rect = event.currentTarget.getBoundingClientRect();
        setMenuAt({ x: rect.left, y: rect.bottom });
      } else {
        setMenuAt({ x: event.clientX, y: event.clientY });
      }
    },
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
  const menu = menuAt && createPortal(
    <ContextMenu
      {...menuAt}
      onClose={() => setMenuAt(null)}
      items={[
        {
          key: "copy", label: t.chat.copyLinkAddress, icon: <Icon glyph={icCopy} size={14} />,
          onSelect: () => void copyPlainText(href).then((ok) => setFailed(ok ? null : t.chat.copyFailed)),
        },
        "sep",
        { key: "panel", label: t.chat.browserOpenInMeowo, icon: <Icon glyph={icGlobe} size={14} />, onSelect: () => open() },
        { key: "external", label: t.chat.browserOpenExternal, icon: <Icon glyph={icExternal} size={14} />, onSelect: () => open(true) },
      ]}
    />, document.body,
  );
  return { events, open, preview: menu ?? preview };
}
