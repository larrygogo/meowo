// 设置 › Agent 展开行里「新会话默认」下面的三项：命令、启动参数、环境变量。
// 都按 agent 分开存在后端（settings.json 的 agent_launch；环境变量的值在系统加密存储里，
// 界面只拿得到名字）。
//
// 排版：标签在上、输入框占满整行，三项左边线一致。参数切成可单独删的标签块，后面接着打字；
// 环境变量也收在一个框里：已存的变量显示成标签块（只有名字），框尾是「名字 = 值」两段输入，
// 回车添加，同名再加一次就是替换。值是机密，输入时打码、保存后不回显。
import { useEffect, useRef, useState } from "react";
import {
  agentLaunchInfo,
  setAgentCommand,
  setAgentEnv,
  setAgentLaunchArgs,
  type AgentDescriptor,
  type AgentLaunchConfig,
  type AgentLaunchInfo,
} from "../../api";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { Icon } from "../../icons/Icon";
import { icClose } from "../../icons/glyphs";
import { Dropdown } from "../menu";
import { codexEffortArgs, joinArgs, splitArgs } from "../../features/modelMode/launchArgs";
import { InfoTip } from "./InfoTip";
import { SecretInput } from "./SecretInput";
import type { RegisterDirtyGuard } from "./SharedRules";

const EMPTY: AgentLaunchConfig = { command: "", args: "", env_names: [] };

const RemoveIcon = () => <Icon glyph={icClose} size={12} />;

export function AgentLaunchCustom({ agent, config, registerDirtyGuard }: {
  agent: AgentDescriptor;
  config?: AgentLaunchConfig;
  registerDirtyGuard?: RegisterDirtyGuard;
}) {
  const t = useT();
  const id = agent.id;
  const saved = config ?? EMPTY;
  const [info, setInfo] = useState<AgentLaunchInfo | null>(null);
  const [command, setCommand] = useState(saved.command);
  const [argDraft, setArgDraft] = useState("");
  const [newName, setNewName] = useState("");
  const [newValue, setNewValue] = useState("");
  const [error, setError] = useState<{ field: "command" | "args" | "env"; text: string } | null>(null);
  const argInput = useRef<HTMLInputElement>(null);
  // 参数的最新值和保存队列：失焦提交草稿紧接着点叉删除（或连按两次回车）时，第二次操作要基于
  // 第一次的结果，且按顺序落盘，不能拿 props 里的旧值覆盖掉（redteam-3 N6）。
  const argsLatest = useRef(saved.args);
  const argsQueue = useRef<Promise<unknown>>(Promise.resolve());
  const envName = useRef<HTMLInputElement>(null);
  const envValue = useRef<HTMLInputElement>(null);
  const draftStateRef = useRef({ dirty: false, envDirty: false, argDirty: false });
  const envDirty = !!(newName.trim() || newValue);
  const argDirty = !!argDraft.trim();
  draftStateRef.current = {
    dirty: envDirty || argDirty || command.trim() !== saved.command,
    envDirty,
    argDirty,
  };
  useEffect(() => {
    if (!registerDirtyGuard) return;
    return registerDirtyGuard(`agent-launch-${id}`, {
      isDirty: () => draftStateRef.current.dirty,
      hold: () => {
        if (draftStateRef.current.envDirty) envName.current?.focus();
        else if (draftStateRef.current.argDirty) argInput.current?.focus();
        else document.getElementById("agent-command-" + id)?.focus();
      },
    });
  }, [id, registerDirtyGuard]);

  // 别处（另一个设置窗、手机）改了，跟上。
  useEffect(() => setCommand(saved.command), [saved.command]);
  useEffect(() => { argsLatest.current = saved.args; }, [saved.args]);
  useEffect(() => {
    let alive = true;
    agentLaunchInfo(id).then((next) => { if (alive) setInfo(next); }).catch(() => {});
    return () => { alive = false; };
  }, [id, saved.command, saved.args]);

  const fail = (field: "command" | "args" | "env") => (e: unknown) => setError({ field, text: formatBackendError(e, t.locale) });

  const saveCommand = (value: string) => {
    const next = value.trim();
    if (next === saved.command) return;
    setError(null);
    setAgentCommand(id, next).then(setInfo).catch(fail("command"));
  };

  // 已存的参数切成标签块；后端存的文本万一切不开（手改过 settings.json），整串当一块显示。
  const toChips = (text: string) => splitArgs(text) ?? (text ? [text] : []);
  const chips = toChips(saved.args);
  const effortLevels = info?.reasoning_levels ?? [];
  const effort = codexEffortArgs(chips).level;
  const effortOptions = effortLevels.map((label) => ({ value: label.toLowerCase(), label }));
  // 配置可能来自更新版本的 CLI，保留当前值，便于用户识别和切回默认。
  if (effort && !effortOptions.some((option) => option.value === effort)) {
    effortOptions.unshift({ value: effort, label: effort });
  }
  const saveArgs = (next: (current: string) => string, onSaved?: () => void) => {
    const before = argsLatest.current;
    const value = next(before);
    if (value === before) return;
    argsLatest.current = value;
    setError(null);
    argsQueue.current = argsQueue.current.then(() =>
      setAgentLaunchArgs(id, value).then(onSaved, (e) => {
        argsLatest.current = before;
        fail("args")(e);
      }),
    );
  };
  const commitArgDraft = () => {
    const typed = argDraft.trim();
    if (!typed) return;
    // 草稿能切开就按块拼回去（已有块里结尾的反斜杠会被加上引号）；切不开（引号没闭合）原样
    // 接在后面，交给后端报错。
    saveArgs((current) => {
      const parts = splitArgs(typed);
      return parts ? joinArgs([...toChips(current), ...parts]) : [current.trim(), typed].filter(Boolean).join(" ");
    }, () => setArgDraft((d) => (d.trim() === typed ? "" : d)));
  };
  const removeArg = (index: number) => saveArgs((current) => joinArgs(toChips(current).filter((_, i) => i !== index)));

  const addEnv = () => {
    const name = newName.trim();
    if (!name || !newValue) return;
    setError(null);
    setAgentEnv(id, name, newValue)
      .then(() => { setNewName(""); setNewValue(""); envName.current?.focus(); })
      .catch(fail("env"));
  };
  const removeEnv = (name: string) => {
    setError(null);
    setAgentEnv(id, name, null).catch(fail("env"));
  };

  const missing = info?.command_missing ?? null;
  const errorOf = (field: "command" | "args" | "env") =>
    error?.field === field ? <p className="agent-launch-err" role="alert">{error.text}</p> : null;

  return (
    <div className="agent-cfg agent-launch" data-testid={"agent-launch-custom-" + id}>
      <div className="agent-launch-field">
        <div className="agent-launch-head">
          <span className="agent-launch-title">
            <label className="agent-launch-label" htmlFor={"agent-command-" + id}>{t.account.launchCommand}</label>
            <InfoTip tip={t.account.launchCustomNote} />
          </span>
          {saved.command && (
            <button
              type="button"
              className="agent-row-link"
              data-testid={"agent-command-reset-" + id}
              onClick={() => { setCommand(""); saveCommand(""); }}
            >
              {t.account.launchCommandReset}
            </button>
          )}
        </div>
        <input
          id={"agent-command-" + id}
          className={"ns-input agent-launch-input" + (missing ? " is-invalid" : "")}
          data-testid={"agent-command-" + id}
          type="text"
          autoComplete="off"
          spellCheck={false}
          placeholder={info?.default_command ?? ""}
          value={command}
          onChange={(e) => setCommand(e.target.value)}
          onBlur={() => saveCommand(command)}
          onKeyDown={(e) => {
            if (e.key === "Enter") { e.preventDefault(); saveCommand(command); }
            else if (e.key === "Escape") setCommand(saved.command);
          }}
        />
        {missing && (
          <p className="agent-launch-err" role="alert" data-testid={"agent-command-missing-" + id}>
            {t.account.launchCommandMissing}
          </p>
        )}
        {errorOf("command")}
      </div>

      {effortLevels.length > 0 && (
        <div className="agent-launch-field">
          <span className="agent-launch-label">{t.account.launchEffort}</span>
          <Dropdown
            align="left"
            label={t.account.launchEffort}
            value={effort}
            options={[
              { value: "", label: t.account.followCodex },
              ...effortOptions,
            ]}
            onChange={(next) => saveArgs(current => joinArgs(codexEffortArgs(toChips(current)).set(next)))}
          />
        </div>
      )}

      <div className="agent-launch-field">
        <label className="agent-launch-label" htmlFor={"agent-args-" + id}>{t.account.launchArgs}</label>
        {/* 点框里空白处也落到输入框上，和普通输入框手感一致。 */}
        <div
          className={"agent-launch-box" + (error?.field === "args" ? " is-invalid" : "")}
          onMouseDown={(e) => { if (e.target === e.currentTarget) { e.preventDefault(); argInput.current?.focus(); } }}
        >
          {chips.map((arg, i) => (
            <span className="agent-launch-chip" key={i + arg} data-testid={`agent-arg-chip-${id}-${i}`}>
              <span className="agent-launch-chip-text">{arg}</span>
              <button
                type="button"
                className="agent-launch-chip-x"
                aria-label={t.account.launchArgRemove(arg)}
                data-testid={`agent-arg-remove-${id}-${i}`}
                onClick={() => removeArg(i)}
              >
                <RemoveIcon />
              </button>
            </span>
          ))}
          <input
            ref={argInput}
            id={"agent-args-" + id}
            className="agent-launch-inline"
            data-testid={"agent-args-" + id}
            type="text"
            autoComplete="off"
            spellCheck={false}
            placeholder={chips.length ? "" : t.account.launchArgsPlaceholder}
            value={argDraft}
            onChange={(e) => setArgDraft(e.target.value)}
            onBlur={commitArgDraft}
            onKeyDown={(e) => {
              if (e.key === "Enter") { e.preventDefault(); commitArgDraft(); }
              else if (e.key === "Escape") setArgDraft("");
              else if (e.key === "Backspace" && !argDraft && chips.length && !e.repeat) {
                e.preventDefault();
                removeArg(chips.length - 1);
              }
            }}
          />
        </div>
        {errorOf("args")}
        {info?.args_dropped_in_chat && (
          <p className="agent-cfg-note" data-testid={"agent-args-chat-note-" + id}>{t.account.launchArgsChatDropped}</p>
        )}
      </div>

      <div className="agent-launch-field">
        <label className="agent-launch-label" htmlFor={"agent-env-new-name-" + id} data-testid={"agent-env-" + id}>
          {t.account.launchEnv}
        </label>
        <div
          className={"agent-launch-box" + (error?.field === "env" ? " is-invalid" : "")}
          onMouseDown={(e) => { if (e.target === e.currentTarget) { e.preventDefault(); envName.current?.focus(); } }}
        >
          {saved.env_names.map((name) => (
            <span className="agent-launch-chip" key={name} data-testid={`agent-env-row-${id}-${name}`} data-tip={t.account.launchEnvSaved}>
              <span className="agent-launch-chip-text">{name}</span>
              <span className="agent-launch-chip-mask" aria-hidden="true">=••••</span>
              <button
                type="button"
                className="agent-launch-chip-x"
                aria-label={t.account.launchEnvRemove(name)}
                data-testid={`agent-env-remove-${id}-${name}`}
                onClick={() => removeEnv(name)}
              >
                <RemoveIcon />
              </button>
            </span>
          ))}
          <span className="agent-launch-pair">
            <input
              ref={envName}
              id={"agent-env-new-name-" + id}
              className="agent-launch-inline agent-launch-inline-name"
              data-testid={"agent-env-new-name-" + id}
              type="text"
              autoComplete="off"
              spellCheck={false}
              placeholder={t.account.launchEnvNamePlaceholder}
              value={newName}
              onChange={(e) => {
                // 习惯一口气打 NAME=：等号直接跳到值。
                const v = e.target.value;
                if (v.endsWith("=")) { setNewName(v.slice(0, -1)); envValue.current?.focus(); }
                else setNewName(v);
              }}
              onKeyDown={(e) => {
                if (e.key === "Enter") { e.preventDefault(); if (newValue) addEnv(); else envValue.current?.focus(); }
                else if (e.key === "Escape") { setNewName(""); setNewValue(""); }
              }}
            />
            <span className="agent-launch-eq" aria-hidden="true">=</span>
            <SecretInput
              ref={envValue}
              className="agent-launch-inline"
              data-testid={"agent-env-new-value-" + id}
              autoComplete="new-password"
              spellCheck={false}
              aria-label={t.account.launchEnvValuePlaceholder}
              placeholder={t.account.launchEnvValuePlaceholder}
              value={newValue}
              onChange={(e) => setNewValue(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") { e.preventDefault(); addEnv(); }
                else if (e.key === "Escape") setNewValue("");
                else if (e.key === "Backspace" && !newValue) { e.preventDefault(); envName.current?.focus(); }
              }}
            />
          </span>
          <button
            type="button"
            className="agent-row-link agent-launch-add"
            data-testid={"agent-env-add-" + id}
            disabled={!newName.trim() || !newValue}
            onClick={addEnv}
          >
            {t.account.launchEnvAdd}
          </button>
        </div>
        {errorOf("env")}
      </div>
    </div>
  );
}
