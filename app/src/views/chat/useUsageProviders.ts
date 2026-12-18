import { useState, useEffect } from "react";
import { getAccounts, listProfiles, profileTokenUsage, usageName, type AgentId } from "../../api";
import { useAgents } from "../../useAgents";
import { isSignedIn } from "../../profileLabel";
import { byHour, sumSlots, totalTokens } from "../usage/tokenBuckets";

type UsageAccount = { provider: string; profile: string | null; api?: boolean };
export type UsageProvider = UsageAccount & { name: string; tokens?: number | null };

export function useUsageProviders(reloadKey: string, minute: number, tokenTick: number): UsageProvider[] | null {
  const { agents } = useAgents();
  // null = 还没读完：这时不写「使用量」占位，免得先闪一下再换成各家。
  const [list, setList] = useState<UsageAccount[] | null>(null);
  const [totals, setTotals] = useState(new Map<UsageAccount, number | null>());
  useEffect(() => {
    let alive = true;
    for (const account of list ?? []) {
      if (!account.api || !account.profile) continue;
      const save = (value: number | null) => {
        if (alive) setTotals((prev) => new Map([...prev].filter(([key]) => list?.includes(key))).set(account, value));
      };
      profileTokenUsage(account.provider as AgentId, account.profile)
        .then((data) => save(data.supported ? totalTokens(sumSlots(byHour(data.buckets, Date.now()))) : null))
        .catch(() => save(null));
    }
    return () => { alive = false; };
  }, [list, minute, tokenTick]);
  useEffect(() => {
    let alive = true;
    getAccounts()
      .then((accts) => {
        const wanted = accts.filter((a) => a.active_is_api || (a.account != null && (a.usage_supported_any ?? a.usage_supported) && !a.relay_enabled));
        return Promise.all(wanted.map((a) =>
          a.active_is_api && a.active_profile_id
            ? { provider: a.provider, profile: a.active_profile_id, api: true }
            : listProfiles(a.provider as AgentId)
            .then((rows) => {
              const active = rows.find((p) => p.active);
              // 当前账号得是登录着的：要重新登录的账号查了也只会回「需要登录」。
              if (active?.api && active.id) return { provider: a.provider, profile: active.id, api: true };
              return !a.active_is_api && active && isSignedIn(active) ? { provider: a.provider, profile: active.id } : null;
            })
            .catch(() => a.active_is_api ? null : { provider: a.provider, profile: null }),
        ));
      })
      .then((rows) => { if (alive) setList(rows.filter((r): r is { provider: string; profile: string | null } => r !== null)); })
      .catch(() => { if (alive) setList([]); });
    return () => { alive = false; };
  }, [reloadKey]);
  return list?.map((o) => ({ ...o, tokens: totals.get(o), name: usageName(agents ?? [], o.provider) })) ?? null;
}
