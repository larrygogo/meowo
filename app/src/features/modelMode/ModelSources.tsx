import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { modelSources, type AgentDescriptor, type ModelSource, type ModelSourceView } from "../../api";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icCheck, icChevronDown, icUserCircle } from "../../icons/glyphs";
import { agentAssets, tintStyle } from "../../providers";
import type { ModelMenuItem } from "../../views/chat/ModelMenu";
import { useMenuPopup } from "../../views/menu";
import "./modelSources.css";

type Agent = Pick<AgentDescriptor, "id" | "display_name"> & Partial<Pick<AgentDescriptor, "moves_sessions_across_accounts">>;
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
  /** 新建页还要靠账号清单决定是否启用固定模型按钮，打开菜单时复用同一份结果。 */
  catalog?: Catalog;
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
type Account = { id: string | null; label: string; current: boolean; selected: boolean };

export function ModelAccountDropdown({ accounts, onSelect }: {
  accounts: Account[];
  onSelect: (id: string | null) => void;
}) {
  const t = useT();
  const ui = useMenuPopup({ align: "left" });
  const listId = useId();
  const selected = accounts.find((account) => account.selected);
  // 窄窗里长邮箱按按钮宽度换行后，弹层高度和左右边界都要按实际尺寸重算。
  const { relayout, pos } = ui;
  useLayoutEffect(() => { if (pos.width) relayout(); }, [relayout, pos.width]);
  if (!selected) return null;
  return (
    <div className="chat-model-quick-section model-account-dropdown" ref={ui.ref}
      onBlur={(e) => {
        if (e.relatedTarget && !e.currentTarget.contains(e.relatedTarget)) ui.setOpen(false);
      }}
      onKeyDown={(e) => {
        // 外层模型菜单也用方向键和 Esc。账号展开时只操作这一层，不能顺手选模型或关掉外层。
        if (!ui.open && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
          e.preventDefault();
          e.stopPropagation();
          ui.setOpen(true);
        } else if (ui.open) {
          e.stopPropagation();
          if (e.key === "Escape") {
            e.preventDefault();
            ui.setOpen(false);
            ui.btnRef.current?.focus();
          } else ui.onKeyDown(e);
        }
      }}>
      <button type="button" ref={ui.btnRef} className={"dd-btn" + (ui.open ? " open" : "")}
        aria-label={t.chat.modelSourceSwitch} aria-description={selected.label} aria-haspopup="listbox"
        aria-expanded={ui.open} aria-controls={ui.open ? listId : undefined} data-tip={selected.label}
        onClick={(e) => { e.currentTarget.focus({ preventScroll: true }); ui.toggle(); }}>
        <span className="dd-val">
          <Icon glyph={icUserCircle} size={16} />
          <span className="dd-label">{selected.label}</span>
        </span>
        <Icon glyph={icChevronDown} size={14} className="dd-chev" />
      </button>
      {ui.open && (
        <div id={listId} ref={ui.menuRef} role="listbox" aria-label={t.chat.modelSourceSwitch}
          className="dd-menu" style={{ position: "fixed", ...pos }}>
          {accounts.map(({ id, label, current, selected }) => (
            <button key={JSON.stringify(id)} type="button" role="option" tabIndex={-1}
              aria-selected={selected} aria-current={current || undefined} className={"dd-item" + (selected ? " sel" : "")}
              onClick={() => { ui.setOpen(false); onSelect(id); }}>
              <span>{label}</span>
              {current && <Icon glyph={icCheck} size={16} className="chat-model-check" />}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

export function useModelSources(switcher: ModelSwitcher | undefined, items: ModelMenuItem[], search: boolean) {
  const t = useT();
  const [browsing, setBrowsing] = useState<string>();
  // null 是系统默认账号，undefined 才是尚未选择。浏览只过滤清单，选模型后再确认切换。
  const [accountId, browseAccount] = useState<string | null>();
  const browse = (id: string) => { setBrowsing(id); browseAccount(undefined); };
  const selected = browsing ?? switcher?.provider ?? "";
  const [loaded, setCatalog] = useState<Catalog>({});
  const catalog = switcher?.catalog ?? loaded;
  const [version, setVersion] = useState(0);
  const current = switcher?.provider;
  const sessionId = switcher?.sessionId;
  const cwd = switcher?.cwd;
  const agents = switcher?.agents ?? [];
  const visible = search ? agents : agents.filter((a) => a.id === selected);
  const ids = JSON.stringify(visible.filter((a) => !switcher?.catalog?.[a.id]).map((a) => a.id));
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
  const accounts: Account[] = [];
  let showCurrent = !switcher || search || selected === current;
  for (const agent of visible) {
    const catalogRows = catalog[agent.id] ?? [];
    const before = rows.length;
    const own = agent.id === current;
    const chosen = own ? switcher?.chosen : undefined;
    const from = own && sessionId !== undefined ? catalogRows.find((s) => s.current) : undefined;
    const isSelected = (source: ModelSourceView) => own && (chosen
      ? chosen.source.id === source.id && chosen.source.relay === source.relay
      : source.current);
    const canSwitch = !own || sessionId === undefined || (!!from && agent.moves_sessions_across_accounts !== false);
    const sources = catalogRows.filter((s) => isSelected(s) || (canSwitch && s.models.length > 0));
    const browsingAccounts = !search && sources.length > 1;
    const viewed = sources.find((s) => s.id === accountId)
      ?? sources.find((s) => own ? isSelected(s) : s.current) ?? sources[0];
    if (browsingAccounts && own) showCurrent = isSelected(viewed);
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
      if (browsingAccounts) {
        const option = { id: source.id, label: account, current: active, selected: source === viewed };
        if (active) accounts.unshift(option);
        else accounts.push(option);
        if (source !== viewed) continue;
      }
      // 活动会话的模型仍走原有切换/排队机制。其他账号用独立标识，严禁按同名模型反查账号。
      if (active && (sessionId !== undefined || (!source.relay && !chosen) || !source.models.length)) {
        rows.push(...items.map((item) => ({ ...item,
          group: browsingAccounts ? item.group : item.group && !source.relay ? group + " · " + item.group : group,
        })));
        continue;
      }
      for (const model of source.models) {
        const live = active && items.find((item) => (item.modelId ?? item.id) === model.id);
        rows.push({
          id: live ? live.id : JSON.stringify([agent.id, source.id, model.id]),
          modelId: model.id, label: model.label || model.id, group: browsingAccounts ? undefined : group, tag: live ? live.tag : undefined,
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
    showCurrent, accounts, browseAccount,
    ready: visible.some((a) => catalog[a.id]?.length),
    loading: visible.some((a) => catalog[a.id] === undefined),
    failed: visible.some((a) => catalog[a.id] === null),
  };
}
