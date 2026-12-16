import { useCallback, useEffect, useRef, useState } from "react";
import { checkAgentUpdates, type AgentUpdateInfo } from "../../api";
import { useTauriEvent } from "../../hooks/useTauriEvent";
import { useT } from "../../i18n";
import { openSettingsAt } from "../../settingsNav";
import { useAgents } from "../../useAgents";

export function AgentUpdateBadge() {
  const t = useT();
  const { name } = useAgents();
  const [updates, setUpdates] = useState<AgentUpdateInfo[]>([]);
  const request = useRef(0);
  const refresh = useCallback(() => {
    // 安装前发出的探测可能更晚返回，不能覆盖新版本。
    const id = ++request.current;
    checkAgentUpdates().then((list) => {
      if (id === request.current) {
        setUpdates(list.filter((info) => info.update_available && info.latest_version != null));
      }
    }).catch(() => {});
  }, []);
  useTauriEvent<{ ok: boolean }>("install-done", ({ payload }) => {
    if (payload.ok) refresh();
  });
  useEffect(() => {
    refresh();
    window.addEventListener("focus", refresh);
    return () => window.removeEventListener("focus", refresh);
  }, [refresh]);

  if (!updates.length) return null;
  const versions = updates.map(({ provider, installed_version, latest_version }) =>
    `${name(provider)} ${installed_version ? installed_version + " → " : ""}${latest_version}`
  );
  return (
    <button
      type="button"
      className="provider-badge agent-row-update"
      data-tip={versions.join("\n")}
      onClick={() => openSettingsAt("accounts")}
    >
      {t.account.rosterUpdate} {updates.length}
    </button>
  );
}
