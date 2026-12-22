import { useEffect, useRef, useState } from "react";
import { modelSources, type AgentDescriptor, type ModelSource, type ModelSourceView } from "../../api";
import { useT } from "../../i18n";
import { agentAssets, tintStyle } from "../../providers";
import type { ModelMenuItem } from "../../views/chat/ModelMenu";
import "./modelSources.css";

type Agent = Pick<AgentDescriptor, "id" | "display_name">;
export type SourcePick = {
  provider: string;
  account: string;
  source: ModelSource;
  from?: ModelSource;
  model: string;
  label: string;
  models: ModelSourceView["models"];
};
export type ModelSwitcher = {
  agents: Agent[];
  provider: string;
  chosen?: SourcePick;
  switching?: boolean;
  sessionId?: number;
  cwd?: string | null;
  pick: (choice: SourcePick) => void;
  refresh?: () => void;
};

export function AgentRail({ agents, selected, onSelect }: {
  agents: Agent[]; selected: string; onSelect: (id: string) => void;
}) {
  const t = useT();
  return <div className="model-agent-rail" role="group" aria-label={t.newSession.agent}>
    {agents.map(({ id, display_name }) => {
      const { Icon } = agentAssets(id);
      return <button key={id} type="button" aria-pressed={id === selected} aria-label={display_name}
        data-tip={display_name} onClick={() => onSelect(id)}>
        <span style={tintStyle(id)} aria-hidden="true"><Icon /></span>
      </button>;
    })}
  </div>;
}

type SourceRows = ModelMenuItem & { pick?: SourcePick };
type Catalog = Record<string, ModelSourceView[] | null>;

export function useModelSources(switcher: ModelSwitcher | undefined, items: ModelMenuItem[], search: boolean) {
  const t = useT();
  const [browsing, browse] = useState<string>();
  const selected = browsing ?? switcher?.provider ?? "";
  const [catalog, setCatalog] = useState<Catalog>({});
  const [version, setVersion] = useState(0);
  const current = switcher?.provider;
  const sessionId = switcher?.sessionId;
  const cwd = switcher?.cwd;
  const agents = switcher?.agents ?? [];
  const visible = search ? agents : agents.filter((a) => a.id === selected);
  const ids = JSON.stringify(visible.map((a) => a.id));
  const requests = useRef(new Map<string, Promise<ModelSourceView[]>>());
  useEffect(() => {
    let cancelled = false;
    const providers: string[] = JSON.parse(ids);
    for (const id of providers) {
      const sid = id === current ? sessionId : undefined;
      const key = JSON.stringify([id, sid, cwd, version]);
      let pending = requests.current.get(key);
      if (!pending) {
        pending = Promise.resolve().then(() => modelSources(id, sid, cwd));
        requests.current.set(key, pending);
      }
      void pending.catch(() => null).then((result) => {
        if (!cancelled) setCatalog((previous) => ({ ...previous, [id]: Array.isArray(result) ? result : null }));
      });
    }
    return () => { cancelled = true; };
  }, [ids, current, sessionId, cwd, version]);
  const refresh = () => {
    requests.current.clear();
    setCatalog({});
    setVersion((n) => n + 1);
    switcher?.refresh?.();
  };
  const rows: SourceRows[] = [];
  for (const agent of visible) {
    const sources = catalog[agent.id] ?? [];
    const before = rows.length;
    const own = agent.id === current;
    const chosen = own ? switcher?.chosen : undefined;
    const from = own && sessionId !== undefined ? sources.find((s) => s.current) : undefined;
    const isSelected = (source: ModelSourceView) => own && (chosen
      ? chosen.source.id === source.id && chosen.source.relay === source.relay
      : source.current);
    const groupLabel = (name: string) => search && name !== agent.display_name ? [agent.display_name, name].join(" · ") : name;
    if (own && !sources.some(isSelected)) {
      rows.push(...items.map((item) => ({ ...item, group: groupLabel(item.group || agent.display_name) })));
    }
    for (const source of sources) {
      const kind = source.relay ? t.chat.modelRelay : t.chat.modelOfficial;
      const duplicate = sources.some((s) => s.id !== source.id && s.relay === source.relay && s.name === source.name);
      const account = [kind, source.name, (!source.name || duplicate) && (source.id ?? t.account.systemDefault)].filter(Boolean).join(" · ");
      const group = groupLabel(account);
      const active = isSelected(source);
      // 活动会话的模型仍走原有切换/排队机制。其他账号用独立标识，严禁按同名模型反查账号。
      if (active && (sessionId !== undefined || (!source.relay && !chosen) || !source.models.length)) {
        rows.push(...items.map((item) => ({ ...item,
          group: item.group && !source.relay ? group + " · " + item.group : group,
        })));
        continue;
      }
      for (const model of source.models) {
        const live = active && items.find((item) => (item.modelId ?? item.id) === model.id);
        rows.push({
          id: live ? live.id : JSON.stringify([agent.id, source.id, model.id]),
          modelId: model.id, label: model.label || model.id, group, tag: live ? live.tag : undefined,
          pick: {
            provider: agent.id, account, source: { id: source.id, relay: source.relay },
            from: from && { id: from.id, relay: from.relay },
            model: model.id, label: model.label || model.id, models: source.models,
          },
        });
      }
    }
    // 读不出登录身份或模型清单的 Agent 也可能正常可用：给「默认模型」，用它当前的账号切过去。
    if (!own && sessionId !== undefined && catalog[agent.id] !== undefined && rows.length === before) {
      rows.push({ id: "provider:" + agent.id, label: t.chat.switchProviderDefaultModel, group: agent.display_name });
    }
  }
  return {
    selected, browse, refresh, rows: switcher ? rows : items as SourceRows[],
    showCurrent: !switcher || search || selected === current,
    ready: visible.some((a) => catalog[a.id]?.length),
    loading: visible.some((a) => catalog[a.id] === undefined),
    failed: visible.some((a) => catalog[a.id] === null),
  };
}
