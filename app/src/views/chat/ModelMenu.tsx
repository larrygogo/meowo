import { EffortChoices, effortLabel, type ModelEffort } from "../../features/modelMode/EffortChoices";
import { AgentRail, ModelAccountDropdown, useModelSources, type ModelSwitcher, type SourcePick } from "../../features/modelMode/ModelSources";
import { useRef, useState } from "react";
import { useT } from "../../i18n";
import { ChoiceMenu, type MenuPosition } from "../../features/modelMode/ChoiceMenu";
import { Icon } from "../../icons/Icon";
import { icMenu } from "../../icons/glyphs.chat";
import { icCheck, icClose, icSearch, icRefresh } from "../../icons/glyphs";
import { modelDisplayLabel } from "./modelLabels";
import { modelDetails, modelMatcher, useModelNavigation } from "./modelSearch";

/** group：分段标题（kimi 配置里的 provider，如 `managed:kimi-code`）；缺省归入引擎名那段。 */
export type ModelMenuItem = { id: string; label: string; desc?: string; tag?: string; detail?: string; group?: string | null; modelId?: string };
/** 收藏的其他引擎条目：detail 写引擎名（同名「默认模型」靠它区分）。 */
export type ModelMenuStarred = { id: string; label: string; detail: string };

export function ModelLabel({ name, effort }: { name: string; effort?: string | null }) {
  return (
    <span className="chat-model-label" data-short={[...name].length <= 8 ? "" : undefined}>
      <span className="chat-model-pill-name">{name}</span>
      {effort && <span className="chat-model-pill-effort"> · {effortLabel(effort)}</span>}
    </span>
  );
}

/// 模型按钮的就地菜单（对照 Kimi 输入框上的模型下拉，结构逐段对齐：收藏 → 当前引擎的模型 →
/// 换模型的代价 → 账号，段间分隔线；右缘对齐按钮向左展开）。
///
/// 为什么不再一点就开模型市场：最常见的操作是在同一引擎的两三个模型之间来回换，每次都
/// 弹一个带搜索框的对话框是重操作。每行只放模型名：说明文字放进悬停提示——逐行两行高时
/// 七八个模型就把菜单撑出一屏，提醒与「更多」被挤到看不见（实拍）。
/// 清单还没学到时，探测中/读不到的状态也在菜单里表达（按钮本身只负责开关）。
export function ModelMenu({ title, position, items, currentId, starred = [], effort, probing, unavailable, cacheHint, savesDefault, queuedNote, blocked, loadBlocked, onSelect, onLoad, onMore, onGoTerminal, phone, onClose, switcher }: {
  switcher?: ModelSwitcher;
  /** 当前引擎名（分组头）。 */
  title: string;
  items: ModelMenuItem[];
  /** 当前模型对应的预设 id（见 currentPresetId）；对不上为 null，不打勾。 */
  currentId: string | null;
  /** 模型市场里收藏过的其他引擎条目，置顶成「已收藏」段（对照 Kimi 的 starredModels）。 */
  starred?: ModelMenuStarred[];
  /// 思考程度分段控件（对照 Kimi 菜单里的「思考 Low/High/Max」）。当前模型不支持
  /// （CLI 没报档位）或引擎不支持时不传，整段不显示。
  effort?: ModelEffort;
  position?: MenuPosition;
  probing: boolean;
  /** 读不到清单时的说明；null = 不是这个状态。 */
  unavailable: string | null;
  /** 会话已有内容：换模型会让已缓存的提示词作废，提醒一句。 */
  cacheHint: boolean;
  /** 在这里切换会顺带改写用户 CLI 默认配置时的提醒（chat/availability 的 savesDefaultHint）；不改的不传。 */
  savesDefault?: string | null;
  /** 此刻选了不会立刻切、会排到稍后自动执行时的说明（chat/availability 的 queued）；先说清楚再让人选。 */
  queuedNote?: string | null;
  /** 此刻选模型做不成的原因（availability 的 disabled）：模型项置灰，原因写在清单下面。 */
  blocked?: string | null;
  /** 此刻读不了模型清单的原因：读取入口置灰并写明原因，不再点了才报错。 */
  loadBlocked?: string | null;
  onSelect: (id: string) => void;
  /** 清单还没学到、也没自动去学时的显式入口：点了才让 CLI 弹一次菜单读清单（会往终端写命令）。 */
  onLoad?: () => void;
  /** 旧终端菜单没有 Agent 栏，通过模型市场切换引擎。 */
  onMore?: () => void;
  /** 读不到清单时去终端页用 CLI 自己的菜单切换（远程没有终端页，不给）。 */
  onGoTerminal?: () => void;
  phone: boolean;
  onClose: () => void;
}) {
  const t = useT();
  const [query, setQuery] = useState("");
  const list = useRef<HTMLDivElement>(null);
  const [listHeight, setListHeight] = useState<number>();
  const matches = modelMatcher(query);
  const sources = useModelSources(switcher, items, !!matches);
  type Row = ModelMenuItem & { pick?: SourcePick };
  const groups = new Map<string, Row[]>();
  for (const item of sources.rows) {
    const key = item.group || title;
    const group = groups.get(key) ?? [];
    group.push(item);
    groups.set(key, group);
  }
  // 短清单仍能一眼看完。按筛选前的清单决定搜索框和分组标题，防止输入时跳动或丢失焦点。
  const details = new Map([...groups].map(([key, group]) => [key, modelDetails(group)]));
  const searchable = !!switcher || !!query || items.length + starred.length >= 5 || groups.size > 1 || [...details.values()].some((group) => group.size);
  const favorites = !sources.showCurrent ? [] : matches ? starred.filter((item) => matches(item.label, item.detail, item.id)) : starred;
  const visible = [...groups].map(([name, rows]) => ({
    name,
    rows: matches ? rows.filter((item) => matches(item.label, item.modelId ?? item.id, name, item.desc, item.detail, item.tag)) : rows,
  })).filter((group) => group.rows.length > 0);
  const rows = [...favorites, ...visible.flatMap((group) => group.rows)];
  const nav = useModelNavigation(rows, currentId, query, (value) => {
    // 向上展开的菜单筛到一行时，搜索框会跟着下移。保留筛选前的高度，手机键盘弹起仍可压缩列表。
    if (!query && value) setListHeight(list.current?.offsetHeight);
    setQuery(value);
  });
  const resetList = () => {
    nav.clear(!phone);
    if (list.current) list.current.scrollTop = 0;
  };
  const renderItem = (item: Row, favorite = false) => {
    const active = !favorite && currentId === item.id;
    const label = modelDisplayLabel(item.modelId ?? item.id, item.label);
    const disabled = !favorite && !active && !!blocked;
    const source = favorite ? undefined : details.get(item.group || title)?.get(item.modelId ?? item.id);
    const detail = [source, item.detail].filter(Boolean).join(" · ");
    return (
      <button
        {...nav.rowProps(item.id)}
        type="button"
        key={item.id}
        role="menuitem"
        tabIndex={searchable ? -1 : undefined}
        aria-current={active || undefined}
        className={"chat-model-item" + (active ? " is-active" : "")}
        data-tip={item.desc ?? (source ? item.modelId ?? item.id : item.detail)}
        // aria-disabled 而不是 disabled：项仍可用方向键走到、读屏念得到，只是点了不动。
        aria-disabled={disabled || undefined}
        onClick={() => {
          if (active) { onClose(); return; }
          if (disabled) return;
          if (item.pick && switcher) { onClose(); switcher.pick(item.pick); }
          else onSelect(item.id);
        }}
      >
        <span className="chat-model-item-name">{label}{item.tag && <span className="chat-model-item-tag">{item.tag}</span>}</span>
        {detail && <span className="chat-model-item-detail">{detail}</span>}
        <span className="chat-model-check-slot" aria-hidden="true">
          {active && <Icon glyph={icCheck} size={16} className="chat-model-check" />}
        </span>
      </button>
    );
  };
  const status = (
    <>
      {items.length === 0 && probing && (
        <div className="chat-model-quick-status" role="status">
          <span className="chat-model-spinner" aria-hidden="true" />{t.chat.modelProbing}
        </div>
      )}
      {items.length === 0 && !probing && !unavailable && onLoad && (
        <button type="button" role="menuitem" className="chat-model-item" aria-disabled={!!loadBlocked || undefined} onClick={() => { if (!loadBlocked) onLoad(); }}>
          <span className="chat-model-item-text">
            <span className="chat-model-item-name">{t.chat.modelLoad}</span>
            {loadBlocked && <span className="chat-model-item-desc">{loadBlocked}</span>}
          </span>
        </button>
      )}
      {items.length === 0 && !probing && unavailable && (
        <div className="chat-model-quick-status">
          <span>{unavailable}</span>
          {onGoTerminal && <button type="button" role="menuitem" className="chat-model-item" onClick={onGoTerminal}>{t.chat.modelGoTerminal}</button>}
        </div>
      )}
    </>
  );
  // 手机键盘弹起时，提醒和「更多」跟清单一起滚，避免把模型挤到只剩半行。桌面仍固定在底部。
  const stateNote = items.length > 0 && (blocked ?? queuedNote);
  const defaultNote = (items.length > 0 || effort) && savesDefault;
  const cacheNote = items.length > 0 && cacheHint && t.chat.modelCacheHint;
  const accountMenu = sources.accounts.length > 1 && <ModelAccountDropdown accounts={sources.accounts}
    onSelect={(id) => { sources.browseAccount(id); resetList(); }} />;
  const notes = (
    <>
      {sources.showCurrent && (stateNote || defaultNote || cacheNote) && (
        <div className="chat-model-quick-section chat-model-quick-hint">
          {stateNote && <div role="status">{stateNote}</div>}
          {defaultNote && <div>{defaultNote}</div>}
          {cacheNote && <div>{cacheNote}</div>}
        </div>
      )}
      {!phone && accountMenu}
      {!switcher && onMore && (
        <div className="chat-model-quick-section">
          <button type="button" role="menuitem" className="chat-model-item chat-model-quick-more" onClick={onMore}>
            <Icon glyph={icMenu} size={14} />
            <span className="chat-model-item-name">{t.chat.modelMore}</span>
          </button>
        </div>
      )}
    </>
  );
  const modelList = (
    <div className="chat-model-quick-section is-list" id={nav.listId} ref={list}
      role="group" aria-label={title} style={{ flexBasis: query ? listHeight : undefined }}>
      {favorites.length > 0 && <div className="chat-model-quick-group">
        <div className="chat-model-quick-head">{t.chat.modelStarred}</div>
        {favorites.map((item) => renderItem(item, true))}
      </div>}
      {visible.map(({ name, rows }) => (
        <div className="chat-model-quick-group" key={name}>
          {/* 只有一组时不写组名：一行组名说的就是当前引擎，纯占地方（2026-11-14 实拍「managed:kimi-code」）。 */}
          {((sources.ready && !sources.accounts.length) || groups.size > 1 || favorites.length > 0) && <div className="chat-model-quick-head">{name}</div>}
          {rows.map((item) => renderItem(item))}
        </div>
      ))}
      {sources.loading && !rows.length && <div className="chat-model-quick-status" role="status">{t.chat.modelProbing}</div>}
      {!sources.loading && !rows.length && (matches || !sources.showCurrent || (switcher && !probing && !unavailable && !onLoad)) && (
        <div className="chat-model-picker-empty" role="status">
          {sources.failed ? t.chat.modelSourceFailed : matches ? t.chat.modelSearchEmpty : t.chat.modelSourceEmpty}
        </div>
      )}
      {sources.showCurrent && !matches && status}
      {phone && notes}
    </div>
  );
  // 手机面板整页滚动，Claude 的长清单会把思考档挤出首屏（2026-12-19 实拍）。复用面板的固定底栏。
  const effortSection = sources.showCurrent && effort && (
    <div className="chat-model-quick-section chat-model-effort">
      <span className="chat-model-effort-label">{t.chat.effortLabel}</span>
      <EffortChoices label={t.chat.effortLabel} {...effort} />
    </div>
  );
  return (
    <ChoiceMenu phone={phone} title={t.chat.switchModel} label={title} position={position} onClose={onClose} phoneFooter={effortSection} quick>
      {searchable && (
        <div className="chat-model-quick-section chat-model-search">
          <Icon glyph={icSearch} size={16} />
          <input {...nav.inputProps} autoFocus={!phone} type={sources.ready ? "search" : "text"}
            aria-label={sources.ready ? t.chat.modelSourceSearch : t.chat.modelSearchPlaceholder}
            placeholder={switcher ? t.chat.modelSourceSearch : t.chat.modelSearchPlaceholder} autoCapitalize="none" autoCorrect="off" />
          {query && <button type="button" className="icon-btn" aria-label={t.settings.searchClear} onClick={() => nav.clear()}>
            <Icon glyph={icClose} size={14} />
          </button>}
          {switcher && <button type="button" className="icon-btn" aria-label={t.chat.modelRefresh}
            data-tip={t.chat.modelRefresh} onClick={sources.refresh}><Icon glyph={icRefresh} size={16} /></button>}
        </div>
      )}
      {phone && accountMenu}
      {switcher ? <div className="model-source-panel">
        {switcher.agents.length > 1 && <AgentRail agents={switcher.agents} selected={matches ? "" : sources.selected} onSelect={(id) => {
          sources.browse(id);
          resetList();
        }} />}
        {modelList}
      </div> : modelList}
      {!phone && !switcher && effortSection}
      {!phone && notes}
      {!phone && switcher && effortSection}
    </ChoiceMenu>
  );
}
