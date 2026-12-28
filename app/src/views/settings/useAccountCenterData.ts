// 设置中心（Agent 页 + AI 提供商账号页）共用的唯一数据源：避免两个常驻 AccountSection 实例
// 各自轮询、各发一份 getAccounts/refreshUsage 请求，同时把登录/安装进行态和刚安装完的跨页高亮统一起来。
import { useCallback, useEffect, useRef, useState } from "react";
import {
  checkAgentUpdates,
  getAccounts,
  installedAgentVersions,
  listAllAgents,
  recheckAgents,
  refreshUsage,
  type AgentDescriptor,
  type AgentId,
  type AgentUpdateInfo,
  type ProviderAccountPayload,
  type ProviderUsage,
} from "../../api";
import { useInstallOperations } from "../../hooks/useInstallOperations";
import { useLoginOperations } from "../../hooks/useLoginOperations";
import { useTauriEvent } from "../../hooks/useTauriEvent";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { ACTIVE_PROFILE_CHANGED } from "../island/useIslandUsage";
import { usageFailure, type UsageFailure } from "../usage/usageView";

export function useAccountCenterData() {
  const t = useT();
  const [payloads, setPayloads] = useState<ProviderAccountPayload[]>([]);
  const [usageMap, setUsageMap] = useState<Record<string, ProviderUsage>>({});
  const [refreshingSet, setRefreshingSet] = useState<Set<string>>(new Set());
  const [errMap, setErrMap] = useState<Record<string, UsageFailure | null>>({});
  const [agents, setAgents] = useState<AgentDescriptor[] | null>(null);
  const [agentsError, setAgentsError] = useState(false);
  const [accountsError, setAccountsError] = useState(false);
  const [recheckingAll, setRecheckingAll] = useState(false);
  const [recheckError, setRecheckError] = useState<string | null>(null);
  const [updateMap, setUpdateMap] = useState<Record<string, AgentUpdateInfo>>({});
  const [usageRefreshedAt, setUsageRefreshedAt] = useState<Record<string, number>>({});
  // 装完后标记「刚安装」，账号页据此高亮对应「登录」按钮；点过登录或刷新页面后自动消退。
  const [justInstalled, setJustInstalled] = useState<Record<string, boolean>>({});
  const payloadsRef = useRef(payloads);
  payloadsRef.current = payloads;

  const refreshAgentUpdates = useCallback(() => {
    installedAgentVersions()
      .then((list) => {
        if (!Array.isArray(list)) return;
        // 先叠本机版本、不覆盖已有联网结果：聚焦重查时更新徽章不该先闪没再回来。
        setUpdateMap((prev) => {
          const next: Record<string, AgentUpdateInfo> = { ...prev };
          list.forEach((info) => {
            const old = prev[info.provider];
            next[info.provider] = old ? { ...old, installed_version: info.installed_version } : info;
          });
          return next;
        });
      })
      .catch(() => {})
      .then(() => checkAgentUpdates())
      .then((list) => {
        if (!Array.isArray(list)) return;
        const next: Record<string, AgentUpdateInfo> = {};
        list.forEach((info) => { next[info.provider] = info; });
        setUpdateMap(next);
      })
      .catch(() => {});
  }, []);

  const refreshInstalled = useCallback((): Promise<void> =>
    listAllAgents()
      .then((list) => {
        if (!Array.isArray(list)) return;
        setAgents(list);
        setAgentsError(false);
        refreshAgentUpdates();
      })
      .catch(() => setAgentsError(true)),
  [refreshAgentUpdates]);

  const doRefresh = useCallback((provider: string) => {
    setRefreshingSet((s) => new Set([...s, provider]));
    setErrMap((m) => ({ ...m, [provider]: null }));
    const startedAt = Date.now();
    refreshUsage(provider)
      .then((u) => {
        setUsageMap((m) => ({ ...m, [provider]: u }));
        setUsageRefreshedAt((m) => ({ ...m, [provider]: Date.now() }));
      })
      .catch((e) => {
        setErrMap((m) => ({ ...m, [provider]: usageFailure(e) }));
      })
      .finally(() => {
        // 最短转 500ms：本地(codex)/缓存(60s 内)刷新近乎瞬时，避免 spinner 一闪即逝。
        const wait = Math.max(0, 500 - (Date.now() - startedAt));
        window.setTimeout(() => {
          setRefreshingSet((s) => {
            const next = new Set(s);
            next.delete(provider);
            return next;
          });
        }, wait);
      });
  }, []);

  const loadAccounts = useCallback(() => {
    getAccounts()
      .then((ps) => {
        if (!Array.isArray(ps)) return;
        setAccountsError(false);
        setPayloads(ps);
        const initial: Record<string, ProviderUsage> = {};
        ps.forEach((p) => { if (p.usage) initial[p.provider] = p.usage; });
        setUsageMap(initial);
        ps.filter((p) => p.account != null && p.usage_supported && !p.relay_enabled)
          .forEach((p) => doRefresh(p.provider));
      })
      .catch(() => setAccountsError(true));
  }, [doRefresh]);

  const clearJustInstalled = useCallback((provider: string) => {
    setJustInstalled((prev) => {
      if (!prev[provider]) return prev;
      const next = { ...prev };
      delete next[provider];
      return next;
    });
  }, []);

  const recheckAllAgents = useCallback(async () => {
    if (recheckingAll) return;
    setRecheckingAll(true);
    setRecheckError(null);
    try {
      await recheckAgents();
      await refreshInstalled();
    } catch (e) {
      setRecheckError(formatBackendError(e, t.locale));
      await refreshInstalled();
    } finally {
      setRecheckingAll(false);
    }
  }, [recheckingAll, refreshInstalled, t.locale]);

  const recheckOneAgent = useCallback(async () => {
    setRecheckError(null);
    try {
      await recheckAgents();
      await refreshInstalled();
    } catch (e) {
      setRecheckError(formatBackendError(e, t.locale));
      await refreshInstalled();
    }
  }, [refreshInstalled, t.locale]);

  const loginOperations = useLoginOperations((event) => {
    if (event.outcome === "success") {
      clearJustInstalled(event.provider);
      loadAccounts();
    }
  });
  const installOperations = useInstallOperations((event) => {
    if (event.ok) {
      setJustInstalled((prev) => ({ ...prev, [event.provider]: true }));
      void refreshInstalled();
    }
  });

  useEffect(() => {
    void refreshInstalled();
    loadAccounts();
  }, [loadAccounts, refreshInstalled]);

  useEffect(() => {
    const onFocus = () => {
      void refreshInstalled();
      getAccounts()
        .then((ps) => {
          setAccountsError(false);
          setPayloads(ps);
          setUsageMap((m) => {
            const next = { ...m };
            ps.forEach((p) => { if (p.usage && !next[p.provider]) next[p.provider] = p.usage; });
            return next;
          });
        })
        .catch(() => {});
    };
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [refreshInstalled]);

  useTauriEvent<string>(ACTIVE_PROFILE_CHANGED, ({ payload: provider }) => {
    const drop = <T,>(m: Record<string, T>) => {
      if (!(provider in m)) return m;
      const next = { ...m };
      delete next[provider];
      return next;
    };
    setUsageMap(drop);
    setUsageRefreshedAt(drop);
    setErrMap(drop);
    getAccounts()
      .then((ps) => {
        if (!Array.isArray(ps)) return;
        setAccountsError(false);
        setPayloads(ps);
        const row = ps.find((p) => p.provider === provider);
        if (row?.usage) setUsageMap((m) => ({ ...m, [provider]: row.usage! }));
        if (row && row.account != null && row.usage_supported && !row.relay_enabled) doRefresh(provider);
      })
      .catch(() => setAccountsError(true));
  });

  useEffect(() => {
    const id = window.setInterval(() => {
      payloadsRef.current
        .filter((p) => p.account != null && p.usage_supported && !p.relay_enabled)
        .forEach((p) => doRefresh(p.provider));
    }, 5 * 60_000);
    return () => window.clearInterval(id);
  }, [doRefresh]);

  const startLogin = useCallback((provider: AgentId, profile?: string | null) => {
    clearJustInstalled(provider);
    return loginOperations.start(provider, { profile });
  }, [clearJustInstalled, loginOperations]);

  return {
    payloads,
    usageMap,
    refreshingSet,
    errMap,
    agents,
    agentsError,
    accountsError,
    recheckingAll,
    recheckError,
    clearRecheckError: () => setRecheckError(null),
    updateMap,
    usageRefreshedAt,
    justInstalled,
    clearJustInstalled,
    refreshAgentUpdates,
    refreshInstalled,
    doRefresh,
    loadAccounts,
    recheckAllAgents,
    recheckOneAgent,
    loginOperations,
    installOperations,
    startLogin,
  };
}

export type AccountCenterData = ReturnType<typeof useAccountCenterData>;
