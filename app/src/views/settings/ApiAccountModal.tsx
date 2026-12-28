// 添加 / 编辑 API 账号的弹窗。凭据是 API Key，不登录；地址、默认模型、凭据请求头和附加变量
// 跟着账号走，启动会话时随账号注入（后端 profile::env_of）。
//
// 排法照设置项的规矩：文本项标签在上、输入框占满一行；下拉项标签在左、下拉靠右；附加变量一行一个开关。
// 密钥明文显示，理由同 RelayAccess：粘错一个字符就是 401，用户要能肉眼核对。
import { useEffect, useRef, useState } from "react";
import {
  createApiProfile,
  getProfileApiSecret,
  listProfileApiModels,
  renameProfile,
  updateApiProfile,
  type AgentId,
  type ProfileApi,
  type ProfileView,
  type RelayAuth,
} from "../../api";
import type { RelayUi } from "../../generated/contracts/RelayUi";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { AppModal } from "../AppModal";
import { Dropdown } from "../menu";
import { busyProps } from "../../busyButton";
import { ModelPicker } from "./RelayAccess";
import { SecretInput } from "./SecretInput";
import { Switch } from "./widgets";

export function ApiAccountModal({ provider, agentName, relay, modelOptional, profile, onClose, onSaved }: {
  provider: AgentId;
  agentName: string;
  /** 插件声明的接入能力（协议、凭据类型、推荐模型、附加变量）。 */
  relay: RelayUi;
  /** 模型能否留空（后端 api_model_optional）。不能留空时它就是会话的模型。 */
  modelOptional: boolean;
  /** null = 新建；否则编辑这个 API 账号。 */
  profile: ProfileView | null;
  onClose: () => void;
  onSaved: (id: string) => void;
}) {
  const t = useT();
  const a = t.account;
  const editing = profile?.id && profile.api ? { id: profile.id, api: profile.api } : null;
  const [name, setName] = useState(profile?.name ?? "");
  const [baseUrl, setBaseUrl] = useState(editing?.api.base_url ?? "");
  const [secret, setSecret] = useState("");
  const [model, setModel] = useState(editing?.api.model ?? "");
  const [auth, setAuth] = useState<RelayAuth>(editing?.api.auth || relay.default_auth);
  const [protocol, setProtocol] = useState<string>(editing?.api.protocol || relay.default_protocol);
  const [envOptions, setEnvOptions] = useState<string[]>(editing?.api.env_options ?? []);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [models, setModels] = useState<string[]>([]);
  const [modelsLoading, setModelsLoading] = useState(false);
  const [modelsError, setModelsError] = useState<string | null>(null);
  const modelsSeq = useRef(0);

  // 编辑时回填已存的密钥（只走本机 IPC）。
  useEffect(() => {
    if (!editing) return;
    let alive = true;
    getProfileApiSecret(provider, editing.id).then((v) => { if (alive) setSecret(v); }).catch(() => {});
    return () => { alive = false; };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [provider, editing?.id]);

  // 地址、凭据变了，之前拉到的模型列表就不算数了。
  useEffect(() => {
    modelsSeq.current += 1;
    setModels([]);
    setModelsError(null);
    setModelsLoading(false);
  }, [baseUrl, auth, protocol, secret]);

  const fetchModels = () => {
    if (modelsLoading) return;
    if (!baseUrl.trim() || !(secret.trim() || editing)) {
      setModelsError(t.relay.modelFetchNeedConfig);
      return;
    }
    const seq = ++modelsSeq.current;
    setModelsLoading(true);
    setModelsError(null);
    listProfileApiModels(provider, editing?.id ?? null, baseUrl, auth, protocol, secret)
      .then((list) => { if (seq === modelsSeq.current) setModels(list); })
      .catch((e) => { if (seq === modelsSeq.current) setModelsError(t.relay.modelFetchFailed(formatBackendError(e, t.locale))); })
      .finally(() => { if (seq === modelsSeq.current) setModelsLoading(false); });
  };

  const missingFields = [
    ...(baseUrl.trim() === "" ? [a.apiBaseUrl] : []),
    ...((secret.trim() === "" && !editing?.api.has_secret) ? [a.apiKey] : []),
    ...(!modelOptional && model.trim() === "" ? [a.apiModel] : []),
  ];
  const ready = missingFields.length === 0;
  const editCoverageHint = a.apiEditCoverage;

  const save = async () => {
    if (saving || !ready) return;
    setSaving(true);
    setError(null);
    const api: ProfileApi = { base_url: baseUrl.trim(), model: model.trim(), auth, env_options: envOptions, protocol };
    try {
      let id: string;
      if (editing) {
        await updateApiProfile(provider, editing.id, api, secret);
        if (name.trim() !== (profile?.name ?? "").trim()) await renameProfile(provider, editing.id, name.trim());
        id = editing.id;
      } else {
        id = await createApiProfile(provider, name.trim(), api, secret);
      }
      onSaved(id);
    } catch (e) {
      setError(formatBackendError(e, t.locale));
      setSaving(false);
    }
  };

  const authOptions = relay.auth_modes.map((option) => ({
    value: option.value,
    label: option.value === "bearer" ? t.relay.bearer : option.value === "api_key" ? t.relay.apiKeyHeader : option.label,
  }));
  const protocolOptions = relay.protocols;
  const suggestions =
    (relay.suggestions.find((g) => g.protocol === protocol) ?? relay.suggestions.find((g) => g.protocol === ""))?.models ?? [];
  const onEnter = (e: React.KeyboardEvent) => {
    if (e.key === "Enter" && !e.nativeEvent.isComposing) void save();
  };

  return (
    <AppModal label={editing ? a.apiEditTitle : a.apiAddTitle} className="acct-api-modal" onClose={onClose}>
      <div className="chat-modal-title">{editing ? a.apiEditTitle : a.apiAddTitle}</div>
      <div className="acct-api-fields">
        <label className="acct-modal-field">
          <span className="acct-modal-label">{a.apiBaseUrl}</span>
          <input
            className="ns-input acct-modal-input"
            autoFocus={!editing}
            spellCheck={false}
            autoComplete="off"
            value={baseUrl}
            placeholder={a.apiBaseUrlPlaceholder}
            data-testid="api-account-url"
            onChange={(e) => setBaseUrl(e.target.value)}
            onKeyDown={onEnter}
          />
        </label>
        <label className="acct-modal-field">
          <span className="acct-modal-label">{a.apiKey}</span>
          <SecretInput
            className="ns-input acct-modal-input"
            spellCheck={false}
            autoComplete="off"
            value={secret}
            placeholder={a.apiSecretPlaceholder}
            data-testid="api-account-key"
            onChange={(e) => setSecret(e.target.value)}
            onKeyDown={onEnter}
          />
        </label>
        {protocolOptions.length > 0 && (
          <div className="acct-api-row">
            <span className="acct-modal-label">{t.relay.protocol}</span>
            <Dropdown value={protocol} options={protocolOptions} onChange={(v: string) => setProtocol(v)} />
          </div>
        )}
        {authOptions.length > 1 && (
          <div className="acct-api-row">
            <span className="acct-modal-label">{t.relay.authType}</span>
            <Dropdown value={auth} options={authOptions} onChange={(v: RelayAuth) => setAuth(v)} />
          </div>
        )}
        <div className="acct-modal-field">
          <span className="acct-modal-label">{modelOptional ? a.apiModel : a.apiModelRequired}</span>
          <ModelPicker
            value={model}
            fallback={suggestions}
            remote={models}
            loading={modelsLoading}
            error={modelsError}
            placeholder={modelOptional ? a.apiModelPlaceholder(agentName) : a.apiModelRequiredPlaceholder}
            customHint={t.relay.modelHint}
            relayLabel={t.relay.relayModel}
            refreshLabel={modelsLoading ? t.relay.fetchingModels : t.relay.fetchModels}
            onOpen={() => { if (models.length === 0 && !modelsError && (secret.trim() || editing)) fetchModels(); }}
            onRefresh={fetchModels}
            onCommit={setModel}
            allowClear={modelOptional}
          />
        </div>
        <label className="acct-modal-field">
          <span className="acct-modal-label">{a.apiName}</span>
          <input
            className="ns-input acct-modal-input"
            value={name}
            placeholder={a.apiNamePlaceholder}
            data-testid="api-account-name"
            onChange={(e) => setName(e.target.value)}
            onKeyDown={onEnter}
          />
        </label>
        {relay.env_options.length > 0 && (
          <div className="acct-api-env">
            {relay.env_options.map((option) => {
              const on = envOptions.includes(option.id);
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
                    checked={on}
                    label={label}
                    onChange={() => setEnvOptions(on ? envOptions.filter((id) => id !== option.id) : [...envOptions, option.id])}
                  />
                </div>
              );
            })}
          </div>
        )}
      </div>
      {editing?.id && profile?.active && (
        <div className="row-desc is-full acct-api-note">{editCoverageHint}</div>
      )}
      {!ready && (
        <div className="row-desc is-full acct-api-missing" role="status">
          {t.relay.missingFields(missingFields)}
        </div>
      )}
      {error && <div className="chat-modal-error" role="alert">{error}</div>}
      <div className="chat-modal-actions">
        <button type="button" className="ns-btn" onClick={onClose}>{a.cancelEdit}</button>
        <button
          type="button"
          className="ns-btn btn-primary"
          data-testid="api-account-save"
          disabled={!ready}
          {...busyProps(saving, () => void save())}
        >
          {editing ? a.apiSave : a.apiAdd}
        </button>
      </div>
    </AppModal>
  );
}
