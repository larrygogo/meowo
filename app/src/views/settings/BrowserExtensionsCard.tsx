// 通用 › 运行 › 面板浏览器扩展（仅 Windows WebView2）。
// 独立于 About.tsx 存放（About 已在行数棘轮基线中），也不与管理 Agent 技能/MCP 的 ExtensionsSection 撞名。
import { useCallback, useEffect, useState } from "react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import {
  addCustomBrowserExtension,
  listBrowserExtensions,
  openBrowserExtensionPage,
  removeCustomBrowserExtension,
  setBrowserExtensionsEnabled,
  toggleBrowserExtension,
  type BrowserExtensionItem,
  type BrowserExtensionList,
} from "../../api";
import { useTauriEvent } from "../../hooks/useTauriEvent";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { isWindows } from "../../platform";
import { busyProps } from "../../busyButton";
import { Icon } from "../../icons/Icon";
import { icFolderOpen, icRefresh, icTrash } from "../../icons/glyphs";
import { InfoTip, SearchHint } from "./InfoTip";
import { Switch } from "./widgets";

export function BrowserExtensionsCard() {
  const t = useT();
  const win = isWindows();
  const [data, setData] = useState<BrowserExtensionList | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(() => {
    if (!win) return;
    listBrowserExtensions()
      .then((next) => setData(next))
      .catch((err) => setError(formatBackendError(err, t.locale)));
  }, [win, t.locale]);

  useEffect(() => {
    load();
  }, [load]);

  useTauriEvent<void>("browser-extensions-changed", () => {
    load();
  });

  if (!win) return null;

  const copy = t.settings.browserExt;
  const masterOn = data?.enabled ?? false;
  const extensions = data?.extensions ?? [];

  const run = async (task: () => Promise<BrowserExtensionList>) => {
    setBusy(true);
    setError(null);
    try {
      setData(await task());
    } catch (err) {
      setError(formatBackendError(err, t.locale));
    } finally {
      setBusy(false);
    }
  };

  const addFolder = async () => {
    try {
      const picked = await openDialog({ directory: true, multiple: false });
      if (typeof picked !== "string" || !picked) return;
      await run(() => addCustomBrowserExtension(picked));
    } catch (err) {
      setError(formatBackendError(err, t.locale));
    }
  };

  const openPage = async (item: BrowserExtensionItem) => {
    setError(null);
    try {
      await openBrowserExtensionPage(item.key);
    } catch (err) {
      setError(formatBackendError(err, t.locale));
    }
  };

  const sourceLabel = (source: BrowserExtensionItem["source"]) => {
    if (source === "edge") return copy.sourceEdge;
    if (source === "chrome") return copy.sourceChrome;
    return copy.sourceCustom;
  };

  const statusMeta = (item: BrowserExtensionItem): { text: string; cls: string } | null => {
    if (!item.enabled) return null;
    if (item.status === "loaded") return { text: copy.statusLoaded, cls: "is-ok" };
    if (item.status === "pending") return { text: copy.statusPending, cls: "" };
    if (item.status === "failed") {
      const detail = item.error ? formatBackendError(item.error, t.locale) : "";
      return { text: detail ? `${copy.statusFailed}：${detail}` : copy.statusFailed, cls: "is-error" };
    }
    return { text: copy.statusIdle, cls: "" };
  };

  return (
    <>
      <div className="row">
        <div className="row-text">
          <div className="row-label">
            {copy.title}
            <InfoTip tip={copy.tip} />
          </div>
          <SearchHint text={t.settings.searchHint.browserExt} />
        </div>
        <Switch
          checked={masterOn}
          busy={busy}
          onChange={() => void run(() => setBrowserExtensionsEnabled(!masterOn))}
          label={copy.title}
        />
      </div>
      {masterOn && (
        <>
          <div className="row row-sub bext-head">
            <div className="row-desc bext-notice">{copy.isolatedNotice}</div>
            <div className="bext-actions">
              <button type="button" className="ns-btn bext-btn" {...busyProps(busy, () => void addFolder())}>
                <Icon glyph={icFolderOpen} size={14} />
                {copy.addFolder}
              </button>
              <button type="button" className="ns-btn bext-btn" aria-label={copy.refresh} {...busyProps(busy, load)}>
                <Icon glyph={icRefresh} size={14} />
                {copy.refresh}
              </button>
            </div>
          </div>
          {error && (
            <div className="row row-sub">
              <div className="bext-error" role="alert">{error}</div>
            </div>
          )}
          {extensions.length === 0 ? (
            <div className="row row-sub">
              <div className="row-desc">{copy.empty}</div>
            </div>
          ) : (
            extensions.map((item) => {
              const meta = statusMeta(item);
              const subParts = [
                sourceLabel(item.source),
                item.profile,
                item.version ? `v${item.version}` : null,
              ].filter(Boolean).join(" · ");
              const hints = [
                item.usesSidePanel ? copy.sidePanelHint : null,
                !item.hasKey ? copy.noKeyHint : null,
              ].filter((h): h is string => !!h);
              return (
                <div className="row row-sub bext-item" key={item.key}>
                  <div className="row-text">
                    <div className="row-label bext-name">
                      <span>{item.name}</span>
                      {meta && <span className={`bext-status ${meta.cls}`}>{meta.text}</span>}
                    </div>
                    <div className="row-desc">{subParts}</div>
                    {hints.map((hint) => (
                      <div className="bext-hint" key={hint}>{hint}</div>
                    ))}
                  </div>
                  <div className="bext-item-controls">
                    {item.enabled && item.hasOpenPage && (
                      <button type="button" className="ns-btn bext-btn" onClick={() => void openPage(item)}>
                        {copy.openPage}
                      </button>
                    )}
                    {item.source === "custom" && (
                      <button
                        type="button"
                        className="chat-diff-action"
                        aria-label={`${copy.remove} ${item.name}`}
                        data-tip={copy.remove}
                        {...busyProps(busy, () => void run(() => removeCustomBrowserExtension(item.key)))}
                      >
                        <Icon glyph={icTrash} size={14} />
                      </button>
                    )}
                    <Switch
                      checked={item.enabled}
                      busy={busy}
                      onChange={() => void run(() => toggleBrowserExtension(item.key, !item.enabled))}
                      label={item.name}
                    />
                  </div>
                </div>
              );
            })
          )}
        </>
      )}
    </>
  );
}
