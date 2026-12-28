import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import {
  getRelaySecretStatus,
  getRelaySecrets,
  listRelayModels,
  setRelaySecret,
  type AgentDescriptor,
  type RelayAuth,
  type RelayProtocol,
  type RelayRule,
  type Settings,
} from "../../api";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { Segmented, SavedNote, Switch, useSavedFlash } from "./widgets";
import { SecretInput } from "./SecretInput";
import { Dropdown } from "../menu";
import { Icon } from "../../icons/Icon";
import { icChevronDown, icRefresh } from "../../icons/glyphs";
import { busyProps } from "../../busyButton";
import { pushEscLayer } from "../../escLayers";

type AccessMode = "official" | "relay";

/**
 * RelayAccess 只看这三个字段。
 *
 * 收窄成 Pick 而不是要完整的 `AgentDescriptor`：否则调用方（ProviderCard 手工拼一个 agent 对象）
 * 得为了满足类型去编造它根本不读的字段——比如 `supports_proxy`，随手填个 `false` 就是在说谎。
 */
type RelayAgent = Pick<AgentDescriptor, "id" | "display_name" | "relay">;

const relayDefault = (agent: RelayAgent): RelayRule => ({
  enabled: false,
  base_url: "",
  model: "",
  protocol: agent.relay?.default_protocol ?? "",
  auth: agent.relay?.default_auth ?? "bearer",
  env_options: [],
});

function RelayInput({
  value,
  placeholder,
  secret = false,
  onCommit,
}: {
  value: string;
  placeholder: string;
  secret?: boolean;
  onCommit: (value: string, viaEnter: boolean) => void;
}) {
  const [text, setText] = useState(value);
  useEffect(() => setText(value), [value]);
  const commit = (viaEnter: boolean) => {
    const next = text.trim();
    if (next !== value) onCommit(next, viaEnter);
    else if (viaEnter) onCommit(next, true);
  };
  const sharedProps = {
    className: "ns-input",
    autoComplete: "off",
    spellCheck: false,
    value: text,
    placeholder,
    onChange: (e: React.ChangeEvent<HTMLInputElement>) => setText(e.target.value),
    onBlur: () => commit(false),
    onKeyDown: (e: React.KeyboardEvent<HTMLInputElement>) => {
      if (e.key === "Enter" && !e.nativeEvent.isComposing) {
        e.preventDefault();
        commit(true);
      }
    },
  };
  return secret ? <SecretInput {...sharedProps} /> : <input type="text" {...sharedProps} />;
}

export function modelMenuPlacement(
  rect: Pick<DOMRect, "top" | "bottom">,
  viewportHeight: number,
  contentHeight: number,
) {
  const gap = 5;
  const edge = 6;
  const below = Math.max(0, viewportHeight - rect.bottom - gap - edge);
  const above = Math.max(0, rect.top - gap - edge);
  const wanted = Math.min(260, Math.max(80, contentHeight));
  const opensUp = below < Math.min(wanted, 160) && above > below;
  const available = opensUp ? above : below;
  const maxHeight = Math.max(0, Math.min(wanted, available));
  return {
    opensUp,
    top: opensUp ? Math.max(edge, rect.top - gap - maxHeight) : rect.bottom + gap,
    maxHeight,
  };
}

export function ModelPicker({
  value,
  fallback,
  remote,
  loading,
  error,
  placeholder,
  customHint,
  relayLabel,
  refreshLabel,
  onOpen,
  onRefresh,
  onCommit,
  allowClear = false,
}: {
  value: string;
  fallback: readonly string[];
  remote: string[];
  loading: boolean;
  error: string | null;
  placeholder: string;
  customHint: string;
  relayLabel: string;
  refreshLabel: string;
  onOpen: () => void;
  onRefresh: () => void;
  onCommit: (value: string) => void;
  /** 模型选填时（API 账号）清空也算一次提交；中转的模型必填，清空不提交。 */
  allowClear?: boolean;
}) {
  const [text, setText] = useState(value);
  const [open, setOpen] = useState(false);
  // 已选值用于编辑和提交，只有本次打开后主动输入的文字才用于筛选。
  const [query, setQuery] = useState("");
  const [pos, setPos] = useState({ left: 0, top: 0, width: 0, maxHeight: 260, opensUp: false });
  // ↑/↓ 键盘导航的高亮项（-1 = 无高亮，此时 Enter 走自由文本提交）；输入或重开菜单时复位。
  const [activeIdx, setActiveIdx] = useState(-1);
  const listId = useId();
  const rootRef = useRef<HTMLDivElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  useEffect(() => setText(value), [value]);

  const commit = (next = text) => {
    const trimmed = next.trim();
    if ((trimmed || allowClear) && trimmed !== value) onCommit(trimmed);
  };
  const commitRef = useRef(commit);
  commitRef.current = commit;
  const show = () => {
    setActiveIdx(-1);
    setQuery("");
    setOpen(true);
    onOpen();
  };
  useLayoutEffect(() => {
    if (!open) return;
    const place = () => {
      const rect = rootRef.current?.getBoundingClientRect();
      if (rect) {
        const placement = modelMenuPlacement(
          rect,
          window.innerHeight,
          menuRef.current?.scrollHeight ?? 260,
        );
        setPos({ left: rect.left, width: rect.width, ...placement });
      }
    };
    place();
    window.addEventListener("resize", place);
    window.addEventListener("scroll", place, true);
    return () => {
      window.removeEventListener("resize", place);
      window.removeEventListener("scroll", place, true);
    };
  }, [open, remote.length, fallback.length, loading, error, text]);
  useEffect(() => {
    if (!open) return;
    // 挂 escLayers：焦点移到刷新钮或菜单项上时按 Esc 先收下拉菜单，避免落穿关掉整页设置。
    const popLayer = pushEscLayer();
    const closeOutside = (event: MouseEvent) => {
      const node = event.target as Node;
      if (!rootRef.current?.contains(node) && !menuRef.current?.contains(node)) {
        commitRef.current();
        setOpen(false);
      }
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented) return;
      event.preventDefault();
      setOpen(false);
      setActiveIdx(-1);
    };
    const onFocusIn = (event: FocusEvent) => {
      const node = event.target as Node | null;
      if (node && !rootRef.current?.contains(node) && !menuRef.current?.contains(node)) {
        commitRef.current();
        setOpen(false);
      }
    };
    document.addEventListener("mousedown", closeOutside);
    window.addEventListener("keydown", onKey);
    document.addEventListener("focusin", onFocusIn);
    return () => {
      popLayer();
      document.removeEventListener("mousedown", closeOutside);
      window.removeEventListener("keydown", onKey);
      document.removeEventListener("focusin", onFocusIn);
    };
  }, [open]);

  const remoteSet = new Set(remote);
  const options = [...new Set([...remote, ...fallback])].filter((model) =>
    model.toLowerCase().includes(query.trim().toLowerCase()),
  );
  const choose = (model: string) => {
    setText(model);
    setActiveIdx(-1);
    onCommit(model);
    setOpen(false);
  };

  return (
    <div className={`relay-model-picker${open ? " open" : ""}`} ref={rootRef}>
      <input
        className="relay-model-input"
        value={text}
        placeholder={placeholder}
        autoComplete="off"
        spellCheck={false}
        role="combobox"
        aria-expanded={open}
        aria-haspopup="listbox"
        aria-controls={open ? listId : undefined}
        aria-activedescendant={open && activeIdx >= 0 && activeIdx < options.length ? `${listId}-${activeIdx}` : undefined}
        onFocus={show}
        onChange={(e) => { setText(e.target.value); setQuery(e.target.value); setActiveIdx(-1); setOpen(true); }}
        onKeyDown={(e) => {
          if (e.key === "ArrowDown") {
            e.preventDefault();
            if (!open) { show(); return; }
            setActiveIdx((i) => Math.min(i + 1, options.length - 1));
            return;
          }
          if (e.key === "ArrowUp" && open) {
            e.preventDefault();
            setActiveIdx((i) => Math.max(i - 1, -1));
            return;
          }
          if (e.key === "Enter") {
            // 有键盘高亮项则选中它；否则按自由文本提交（combobox 允许输入任意模型名）。
            const picked = open && activeIdx >= 0 ? options[activeIdx] : undefined;
            if (picked) choose(picked);
            else { commit(); setOpen(false); }
            e.currentTarget.blur();
          }
          if (e.key === "Escape") {
            // 必须 preventDefault：React 合成事件先于 window 冒泡监听（useEscClose），
            // 不吃掉的话它会看到 defaultPrevented=false 把整扇设置窗关掉。也不能 blur——
            // blur 后 activeElement 变 body，useEscClose 的输入框让位守卫同样失效。
            e.preventDefault();
            if (open) {
              // 菜单开着：只收菜单，焦点留在输入框。
              setOpen(false);
              setActiveIdx(-1);
            }
            // 菜单已关：什么都不做——保持聚焦，useEscClose 的输入框守卫自然让位。
          }
        }}
      />
      <button
        className={`relay-model-refresh${loading ? " loading" : ""}`}
        type="button"
        data-tip={refreshLabel}
        aria-label={refreshLabel}
        onMouseDown={(e) => e.preventDefault()}
        {...busyProps(loading, () => { if (!open) { setQuery(""); setActiveIdx(-1); } setOpen(true); onRefresh(); })}
      >
        <Icon glyph={icRefresh} size={14} />
      </button>
      <Icon glyph={icChevronDown} size={12} className="relay-model-chev" />
      {open && createPortal(
        <div
          className={`relay-model-menu${pos.opensUp ? " up" : ""}`}
          ref={menuRef}
          id={listId}
          role="listbox"
          style={{ left: pos.left, top: pos.top, width: pos.width, maxHeight: pos.maxHeight }}
        >
          {options.map((model, i) => (
            <button
              type="button"
              role="option"
              id={`${listId}-${i}`}
              aria-selected={model === value}
              className={`relay-model-option${model === value ? " sel" : ""}${i === activeIdx ? " active" : ""}`}
              key={model}
              onClick={() => choose(model)}
            >
              <span>{model}</span>
              {remoteSet.has(model) && <em>{relayLabel}</em>}
            </button>
          ))}
          {loading && <div className="relay-model-status"><span className="relay-model-spinner" />{refreshLabel}</div>}
          {!loading && error && <div className="relay-model-status error">{error}</div>}
          {!loading && options.length === 0 && !error && <div className="relay-model-status">{customHint}</div>}
          <div className="relay-model-custom">{customHint}</div>
        </div>,
        document.body,
      )}
    </div>
  );
}

export function RelayAccess({
  agent,
  settings,
  patch,
}: {
  agent: RelayAgent;
  settings: Settings | null;
  patch: (p: Partial<Settings>) => Promise<string | null>;
}) {
  const capability = agent.relay;
  if (!capability) return null;
  return <RelayAccessSupported agent={agent} settings={settings} patch={patch} capability={capability} />;
}

function RelayAccessSupported({ agent, settings, patch, capability }: {
  agent: RelayAgent;
  settings: Settings | null;
  patch: (p: Partial<Settings>) => Promise<string | null>;
  capability: NonNullable<AgentDescriptor["relay"]>;
}) {
  const t = useT();
  const relay = settings?.relay ?? { per_agent: {} };
  const rule = relay.per_agent[agent.id] ?? relayDefault(agent);
  // 标签只管「看哪一边」，不管「用哪一边启动」：点标签、方向键都不写 settings。
  // 启动方式只由下方的「改用…」按钮改（leader 2026-11-19：切了 tab 就切了启动方式不好）。
  // picked 为 null 时跟随当前生效的一边——settings 异步加载完成后也能落在正确的一边。
  const [picked, setPicked] = useState<AccessMode | null>(null);
  // 使用中把密钥清空，中转已不可用，会自动回到官方账号；这一句说明为什么启动方式变了。
  const [autoOff, setAutoOff] = useState(false);
  const [secretSaved, setSecretSaved] = useState(false);
  const [secretValue, setSecretValue] = useState("");
  const [err, setErr] = useState<string | null>(null);
  const [remoteModels, setRemoteModels] = useState<string[]>([]);
  const [modelsLoading, setModelsLoading] = useState(false);
  const [modelsError, setModelsError] = useState<string | null>(null);
  const [modelsAttempted, setModelsAttempted] = useState(false);
  const modelsRequestSeq = useRef(0);
  const useRelayBtnRef = useRef<HTMLButtonElement>(null);
  const userEditedRef = useRef(false);
  const prevReadyRef = useRef(false);
  const savedFlash = useSavedFlash();
  const active: AccessMode = rule.enabled ? "relay" : "official";
  const view: AccessMode = picked ?? active;

  useEffect(() => {
    getRelaySecretStatus()
      .then((status) => setSecretSaved(status[agent.id] ?? false))
      .catch(() => {});
    getRelaySecrets()
      .then((secrets) => setSecretValue(secrets[agent.id] ?? ""))
      .catch(() => {});
    setPicked(null);
    setAutoOff(false);
  }, [agent.id]);
  useEffect(() => {
    modelsRequestSeq.current += 1; // 令旧地址/协议的在途响应失效
    setRemoteModels([]);
    setModelsError(null);
    setModelsAttempted(false);
    setModelsLoading(false);
  }, [agent.id, rule.base_url, rule.protocol, rule.auth]);

  const normalizeRule = (next: RelayRule): RelayRule => ({
    ...next,
    protocol: next.protocol || capability.default_protocol,
    auth: next.auth || capability.default_auth,
  });
  const fetchModels = () => {
    if (modelsLoading) return;
    setModelsAttempted(true);
    if (!rule.base_url.trim() || !secretSaved) {
      setModelsError(t.relay.modelFetchNeedConfig);
      return;
    }
    setModelsLoading(true);
    setModelsError(null);
    const seq = ++modelsRequestSeq.current;
    const effective = normalizeRule(rule);
    void listRelayModels(agent.id, effective.base_url, effective.protocol, effective.auth)
      .then((models) => {
        if (seq === modelsRequestSeq.current) setRemoteModels(models);
      })
      .catch((e) => {
        if (seq === modelsRequestSeq.current) setModelsError(t.relay.modelFetchFailed(formatBackendError(e, t.locale)));
      })
      .finally(() => {
        if (seq === modelsRequestSeq.current) setModelsLoading(false);
      });
  };

  const saveRule = async (next: RelayRule) => {
    setErr(null);
    const normalized = normalizeRule(next);
    const e = await patch({
      relay: { per_agent: { ...relay.per_agent, [agent.id]: normalized } },
    });
    setErr(e);
    return e;
  };
  const ready = (next: RelayRule, hasSecret = secretSaved) => {
    const normalized = normalizeRule(next);
    return Boolean(normalized.base_url.trim() && normalized.model.trim() && hasSecret
      && (!capability.protocols.length || normalized.protocol));
  };
  // 改配置只存配置：填齐最后一项也不顺带启用（那同样是没打招呼就换了启动方式）。
  const saveField = (next: RelayRule, viaEnter = false) => {
    userEditedRef.current = true;
    void saveRule({ ...next, enabled: rule.enabled }).then((e) => {
      if (!e && viaEnter) savedFlash.flash();
    });
  };
  const switchTo = (next: AccessMode) => {
    setAutoOff(false);
    if (next === "relay" && !ready(rule)) return;
    void saveRule({ ...rule, enabled: next === "relay" });
  };
  const saveSecret = (value: string, viaEnter = false) => {
    setErr(null);
    const normalized = value.trim();
    if (normalized === secretValue) {
      if (viaEnter) savedFlash.flash();
      return;
    }
    userEditedRef.current = true;
    void setRelaySecret(agent.id, normalized)
      .then(() => {
        const saved = normalized.length > 0;
        setSecretValue(normalized);
        setSecretSaved(saved);
        if (viaEnter) savedFlash.flash();
        if (!saved && rule.enabled) {
          setAutoOff(true);
          void saveRule({ ...rule, enabled: false });
        }
      })
      .catch((e) => setErr(formatBackendError(e, t.locale)));
  };

  // 未启用时把「还差哪几项」直接列出来——「填齐才自动启用」的规则此前只有一句笼统说明,
  // 用户不知道自己还缺什么。
  const missingFields = (() => {
    const n = normalizeRule(rule);
    const out: string[] = [];
    if (!n.base_url.trim()) out.push(t.relay.baseUrl);
    if (!n.model.trim()) out.push(t.relay.model);
    if (!secretSaved) out.push(t.relay.secret);
    if (capability.protocols.length && !n.protocol) out.push(t.relay.protocol);
    return out;
  })();

  const isReady = missingFields.length === 0;
  // 填齐最后一项后仍保持「不打招呼不换启动方式」，只把焦点推进到「改用 API 中转」按钮并提亮为主按钮。
  useEffect(() => {
    const justCompleted = userEditedRef.current && !prevReadyRef.current && isReady;
    prevReadyRef.current = isReady;
    if (justCompleted && active === "official" && view === "relay") {
      useRelayBtnRef.current?.focus();
    }
  }, [active, isReady, view]);

  const authOptions: { value: RelayAuth; label: string }[] = capability.auth_modes.map((option) => ({
    value: option.value,
    label: option.value === "bearer" ? t.relay.bearer : option.value === "api_key" ? t.relay.apiKeyHeader : option.label,
  }));
  const protocolOptions: { value: RelayProtocol; label: string }[] = capability.protocols;
  const fallbackModels = capability.suggestions.find(
    (group) => group.protocol === normalizeRule(rule).protocol,
  )
    ?? capability.suggestions.find((group) => group.protocol === "");

  return (
    <div className="provider-access" data-testid={`agent-access-${agent.id}`}>
      <div className="provider-access-head">
        <span className="row-label">{t.relay.accessMode}</span>
        <Segmented
          value={view}
          label={`${agent.display_name} ${t.relay.accessMode}`}
          options={(["official", "relay"] as const).map((value) => ({
            value,
            label: (
              <>
                {active === value && (
                  <span
                    className="access-live-dot"
                    role="img"
                    aria-label={t.relay.inUse}
                    data-testid={`agent-access-live-${agent.id}`}
                  />
                )}
                {value === "official" ? t.relay.official : t.relay.title}
              </>
            ),
          }))}
          onChange={setPicked}
        />
      </div>
      {view === "official" && (
        <div className="relay-use-row">
          <span className="row-desc">
            {active === "official"
              ? autoOff ? t.relay.secretClearedOff : t.relay.officialDesc
              : t.relay.nowRelay}
          </span>
          {active === "official" ? (
            <span className="provider-badge provider-badge-plan">{t.relay.inUse}</span>
          ) : (
            <button
              type="button"
              className="provider-card-action"
              data-testid={`agent-access-use-official-${agent.id}`}
              onClick={() => switchTo("official")}
            >
              {t.relay.useOfficial}
            </button>
          )}
        </div>
      )}
      {view === "relay" && (
        <>
          <div className="relay-fields">
            <label className="relay-field">
              <span>{t.relay.baseUrl}</span>
              <RelayInput
                value={rule.base_url}
                placeholder={t.relay.baseUrlPlaceholder}
                onCommit={(base_url, viaEnter) => saveField({ ...rule, base_url }, viaEnter)}
              />
            </label>
            <label className="relay-field">
              <span>{t.relay.model}</span>
              <ModelPicker
                value={rule.model}
                placeholder={t.relay.modelPlaceholder}
                fallback={fallbackModels?.models ?? []}
                remote={remoteModels}
                loading={modelsLoading}
                error={modelsError}
                customHint={t.relay.modelHint}
                relayLabel={t.relay.relayModel}
                refreshLabel={modelsLoading ? t.relay.fetchingModels : t.relay.fetchModels}
                onOpen={() => { if (!modelsAttempted) fetchModels(); }}
                onRefresh={fetchModels}
                onCommit={(model) => saveField({ ...rule, model })}
              />
            </label>
            {authOptions.length > 1 && (
              <div className="relay-field relay-select-field">
                <span>{t.relay.authType}</span>
                <Dropdown
                  value={rule.auth}
                  options={authOptions}
                  onChange={(auth: RelayAuth) => saveField({ ...rule, auth })}
                />
              </div>
            )}
            {protocolOptions.length > 0 && (
              <div className="relay-field relay-select-field">
                <span>{t.relay.protocol}</span>
                <Dropdown
                  value={rule.protocol || capability.default_protocol}
                  options={protocolOptions}
                  onChange={(protocol: RelayProtocol) => saveField({ ...rule, protocol })}
                />
              </div>
            )}
            <label className="relay-field relay-secret-field">
              <span>{t.relay.secret}</span>
              <RelayInput
                secret
                value={secretValue}
                placeholder={t.relay.secretPlaceholder}
                onCommit={saveSecret}
              />
            </label>
            {/* 插件声明的附加环境变量（目前只有 claude 的两个）；勾选随规则持久化，启动会话时注入。 */}
            {(capability.env_options?.length ?? 0) > 0 && (
              <div className="relay-field relay-env-options">
                <span>{t.relay.envOptions}</span>
                {capability.env_options!.map((option) => {
                  const selected = (rule.env_options ?? []).includes(option.id);
                  const label =
                    option.id === "disable_nonessential_traffic"
                      ? t.relay.envDisableNonessential
                      : option.id === "no_attribution_header"
                        ? t.relay.envNoAttribution
                        : option.label;
                  return (
                    <div className="relay-env-option" key={option.id}>
                      <span className="relay-env-option-text">
                        <span className="relay-env-option-label">{label}</span>
                        <span className="relay-env-option-desc">{`${option.env[0]}=${option.env[1]}`}</span>
                      </span>
                      <Switch
                        checked={selected}
                        label={label}
                        onChange={() => {
                          const next = new Set(rule.env_options ?? []);
                          if (selected) next.delete(option.id);
                          else next.add(option.id);
                          saveField({ ...rule, env_options: [...next] });
                        }}
                      />
                    </div>
                  );
                })}
              </div>
            )}
          </div>
          <div className="relay-use-row">
            <span className="row-desc">
              {rule.enabled
                ? t.relay.coverage
                : autoOff
                ? t.relay.secretClearedOff
                : missingFields.length
                ? t.relay.missingFields(missingFields)
                : t.relay.readyToUse}
            </span>
            {rule.enabled ? (
              <span className="provider-badge provider-badge-plan">{t.relay.inUse}</span>
            ) : (
              <span className="relay-use-actions">
                <SavedNote shown={savedFlash.shown} fx={savedFlash.fx} />
                <button
                  ref={useRelayBtnRef}
                  type="button"
                  className={isReady && active === "official" ? "sbtn btn-primary" : "provider-card-action"}
                  data-testid={`agent-access-use-relay-${agent.id}`}
                  disabled={!isReady}
                  onClick={() => switchTo("relay")}
                >
                  {t.relay.useRelay}
                </button>
              </span>
            )}
          </div>
        </>
      )}
      {err && <div className="row-desc proxy-err" role="alert">{t.relay.saveFailed(err)}</div>}
    </div>
  );
}
