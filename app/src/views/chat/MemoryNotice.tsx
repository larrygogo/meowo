import { busyProps } from "../../busyButton";
import { lazy, Suspense, useEffect, useState } from "react";
import { createPortal } from "react-dom";
import { invoke } from "@tauri-apps/api/core";
import { useT } from "../../i18n";
import { AppModal } from "../AppModal";
import type { Memory } from "../settings/SharedMemory";
import { formatBackendError } from "../../i18n/errors";

const SharedMemory = lazy(async () => ({ default: (await import("../settings/SharedMemory")).SharedMemory }));

export function MemoryNotice() {
  const t = useT();
  const labels = t.settings.sharedMemory;
  const [count, setCount] = useState(0);
  const [items, setItems] = useState<Memory[]>();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    if (items) return;
    let active = true;
    const refresh = async () => {
      if (document.hidden) return;
      try {
        const total = await invoke<number>("pending_memory_count");
        if (active) setCount(total);
      } catch { /* 远程窗口可能没有公共记忆接口。 */ }
    };
    void refresh();
    const timer = window.setInterval(refresh, 60000);
    window.addEventListener("focus", refresh);
    return () => {
      active = false;
      window.clearInterval(timer);
      window.removeEventListener("focus", refresh);
    };
  }, [items]);

  async function review() {
    setBusy(true);
    try {
      setItems(await invoke<Memory[]>("shared_memory_list"));
    } catch (reason) {
      setError(formatBackendError(reason, t.locale));
    } finally {
      setBusy(false);
    }
  }

  function close() {
    setError("");
    setItems(undefined);
  }

  if (!count && !items && !error) return null;
  return <>
    <button type="button" className="ou-trigger ou-update" {...busyProps(busy, review)}>
      {labels.pendingTitle} <span className="sr-count">{count}</span>
    </button>
    {(items || error) && createPortal(
      <AppModal label={labels.pendingTitle} onClose={close} className="memory-review-modal">
        <div className="settings">
          <div className="row"><strong className="row-text">{labels.pendingTitle}</strong>
            <button type="button" className="sbtn" onClick={close}>{t.chat.close}</button>
          </div>
          {error ? <div role="alert">{error}</div> : <Suspense fallback={null}><SharedMemory pendingItems={items} /></Suspense>}
        </div>
      </AppModal>, document.body)}
  </>;
}
