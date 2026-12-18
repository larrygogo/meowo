import { useCallback, useEffect, useRef, useState } from "react";
import { checkAgentUpdates, type AgentUpdateInfo } from "../../api";
import { busyProps } from "../../busyButton";
import { useInstallOperations } from "../../hooks/useInstallOperations";
import { useDismissable } from "../../hooks/useDismissable";
import { useT } from "../../i18n";
import { confirmAgentUpdate } from "../confirmAgentUpdate";
import { ProviderIcon } from "../usage/orcaParts";
import "./agentUpdates.css";
import { useAgents } from "../../useAgents";

export function AgentUpdateBadge() {
  const t = useT();
  const { name } = useAgents();
  const [updates, setUpdates] = useState<AgentUpdateInfo[]>([]);
  const request = useRef(0);
  const [open, setOpen] = useState(false);
  const [checking, setChecking] = useState(false);
  const wrap = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  useDismissable(wrap, { open, onClose: () => setOpen(false), escFocusReturn: () => trigger.current });
  const refresh = useCallback(() => {
    // 安装前发出的探测可能更晚返回，不能覆盖新版本。
    const id = ++request.current;
    checkAgentUpdates().then((list) => {
      if (id === request.current) {
        const available = list.filter((info) => info.update_available && info.latest_version != null);
        setUpdates(available);
        if (!available.length) setOpen(false);
      }
    }).catch(() => {});
  }, []);
  const installs = useInstallOperations(({ ok }) => {
    if (ok) refresh();
  });
  useEffect(() => {
    refresh();
    window.addEventListener("focus", refresh);
    return () => window.removeEventListener("focus", refresh);
  }, [refresh]);

  if (!updates.length) return null;
  const ready = updates.map((u) => u.provider).filter((id) => installs.states.get(id)?.phase !== "installing");
  const start = async (ids: string[]) => {
    setChecking(true);
    try {
      if (await confirmAgentUpdate(ids, t)) ids.forEach(installs.start);
    } finally {
      setChecking(false);
    }
  };
  return (
    <div ref={wrap} className="cli-updates">
      <button ref={trigger} type="button" className="provider-badge agent-row-update"
        aria-haspopup="dialog" aria-expanded={open} onClick={() => setOpen(!open)}>
        {t.account.rosterUpdate} {updates.length}
      </button>
      {open && (
        <section className="ou-menu cli-update-list" role="dialog" aria-label={t.account.cliUpdates}>
          <header>
            <strong className="ou-roster-name">{t.account.cliUpdates}</strong>
            {ready.length > 1 && (
              <button type="button" className="provider-card-action provider-card-action-sm"
                {...busyProps(checking, () => void start(ready))}>{t.account.updateAllCli}</button>
            )}
          </header>
          {updates.map(({ provider, installed_version, latest_version }) => {
            const op = installs.states.get(provider);
            const failed = op?.phase === "error" || (op?.phase === "done" && !op.ok);
            return (
              <div key={provider} className="cli-update-row">
                <ProviderIcon provider={provider} />
                <div className="cli-update-info">
                  <span>{name(provider)}</span>
                  <span className="ou-muted">{installed_version && installed_version + " → "}{latest_version}</span>
                  {failed && <span role="alert">{t.account.installFailed}</span>}
                </div>
                {op?.phase === "installing" ? <span role="status">{t.account.installing}</span> : (
                  <button type="button" className="provider-card-action provider-card-action-sm"
                    {...busyProps(checking, () => void start([provider]))}>{t.account.update}</button>
                )}
              </div>
            );
          })}
        </section>
      )}
    </div>
  );
}
