// 设置 › Agent 展开行里「新会话默认」下面的三项：命令、启动参数、环境变量。
// 都按 agent 分开存在后端（settings.json 的 agent_launch；环境变量的值在系统加密存储里，
// 界面只拿得到名字）。输入框失焦或回车即保存，和设置页其它文本项一样不另设「保存」按钮；
// 环境变量的值是机密，保存后清空输入框，只显示「已保存」。
import { useEffect, useState } from "react";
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

const EMPTY: AgentLaunchConfig = { command: "", args: "", env_names: [] };

/** 回车提交、Esc 撤回草稿。 */
function submitKeys(onSubmit: () => void, onCancel: () => void) {
  return (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "Enter") {
      e.preventDefault();
      onSubmit();
    } else if (e.key === "Escape") {
      onCancel();
    }
  };
}

export function AgentLaunchCustom({ agent, config }: { agent: AgentDescriptor; config?: AgentLaunchConfig }) {
  const t = useT();
  const id = agent.id;
  const saved = config ?? EMPTY;
  const [info, setInfo] = useState<AgentLaunchInfo | null>(null);
  const [command, setCommand] = useState(saved.command);
  const [args, setArgs] = useState(saved.args);
  const [newName, setNewName] = useState("");
  const [newValue, setNewValue] = useState("");
  const [replacing, setReplacing] = useState<Record<string, string>>({});
  const [error, setError] = useState<{ field: "command" | "args" | "env"; text: string } | null>(null);

  // 别处（另一个设置窗、手机）改了，跟上。
  useEffect(() => setCommand(saved.command), [saved.command]);
  useEffect(() => setArgs(saved.args), [saved.args]);
  useEffect(() => {
    let alive = true;
    agentLaunchInfo(id).then((next) => { if (alive) setInfo(next); }).catch(() => {});
    return () => { alive = false; };
  }, [id, saved.command]);

  const fail = (field: "command" | "args" | "env") => (e: unknown) => setError({ field, text: formatBackendError(e, t.locale) });

  const saveCommand = (value: string) => {
    const next = value.trim();
    if (next === saved.command) return;
    setError(null);
    setAgentCommand(id, next).then(setInfo).catch(fail("command"));
  };
  const saveArgs = () => {
    const next = args.trim();
    if (next === saved.args) return;
    setError(null);
    setAgentLaunchArgs(id, next).catch(fail("args"));
  };
  const saveEnv = (name: string, value: string | null, done?: () => void) => {
    setError(null);
    setAgentEnv(id, name, value).then(() => done?.()).catch(fail("env"));
  };
  const addEnv = () => {
    const name = newName.trim();
    if (!name || !newValue) return;
    saveEnv(name, newValue, () => { setNewName(""); setNewValue(""); });
  };

  const missing = info?.command_missing ?? null;
  const errorOf = (field: "command" | "args" | "env") =>
    error?.field === field ? <p className="agent-launch-err" role="alert">{error.text}</p> : null;

  return (
    <div className="agent-cfg agent-launch" data-testid={"agent-launch-custom-" + id}>
      <div className="row agent-cfg-row agent-launch-row">
        <div className="row-text">
          <div className="row-label">{t.account.launchCommand}</div>
        </div>
        <div className="agent-launch-control">
          <input
            className={"ns-input agent-launch-input" + (missing ? " is-invalid" : "")}
            data-testid={"agent-command-" + id}
            type="text"
            autoComplete="off"
            spellCheck={false}
            aria-label={t.account.launchCommand}
            placeholder={info?.default_command ?? ""}
            value={command}
            onChange={(e) => setCommand(e.target.value)}
            onBlur={() => saveCommand(command)}
            onKeyDown={submitKeys(() => saveCommand(command), () => setCommand(saved.command))}
          />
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
      </div>
      {missing && (
        <p className="agent-launch-err" role="alert" data-testid={"agent-command-missing-" + id}>
          {t.account.launchCommandMissing}
        </p>
      )}
      {errorOf("command")}

      <div className="row agent-cfg-row agent-launch-row">
        <div className="row-text">
          <div className="row-label">{t.account.launchArgs}</div>
        </div>
        <div className="agent-launch-control">
          <input
            className={"ns-input agent-launch-input" + (error?.field === "args" ? " is-invalid" : "")}
            data-testid={"agent-args-" + id}
            type="text"
            autoComplete="off"
            spellCheck={false}
            aria-label={t.account.launchArgs}
            placeholder={t.account.launchArgsPlaceholder}
            value={args}
            onChange={(e) => setArgs(e.target.value)}
            onBlur={saveArgs}
            onKeyDown={submitKeys(saveArgs, () => setArgs(saved.args))}
          />
        </div>
      </div>
      {errorOf("args")}

      <div className="agent-launch-env" data-testid={"agent-env-" + id}>
        <div className="row-label agent-launch-env-title">{t.account.launchEnv}</div>
        {saved.env_names.map((name) => (
          <div className="agent-launch-env-row" key={name} data-testid={`agent-env-row-${id}-${name}`}>
            <code className="agent-launch-env-name">{name}</code>
            <input
              className="ns-input agent-launch-input"
              type="password"
              autoComplete="new-password"
              spellCheck={false}
              aria-label={name}
              placeholder={t.account.launchEnvSaved}
              value={replacing[name] ?? ""}
              onChange={(e) => setReplacing({ ...replacing, [name]: e.target.value })}
              onKeyDown={submitKeys(
                () => {
                  const value = replacing[name];
                  if (value) saveEnv(name, value, () => setReplacing(({ [name]: _, ...rest }) => rest));
                },
                () => setReplacing(({ [name]: _, ...rest }) => rest),
              )}
              onBlur={() => {
                const value = replacing[name];
                if (value) saveEnv(name, value, () => setReplacing(({ [name]: _, ...rest }) => rest));
              }}
            />
            <button
              type="button"
              className="agent-row-link"
              data-testid={`agent-env-remove-${id}-${name}`}
              onClick={() => saveEnv(name, null)}
            >
              {t.account.launchEnvRemove}
            </button>
          </div>
        ))}
        <div className="agent-launch-env-row agent-launch-env-add">
          <input
            className="ns-input agent-launch-input agent-launch-env-name-input"
            data-testid={"agent-env-new-name-" + id}
            type="text"
            autoComplete="off"
            spellCheck={false}
            aria-label={t.account.launchEnvNamePlaceholder}
            placeholder={t.account.launchEnvNamePlaceholder}
            value={newName}
            onChange={(e) => setNewName(e.target.value)}
            onKeyDown={submitKeys(addEnv, () => setNewName(""))}
          />
          <input
            className="ns-input agent-launch-input"
            data-testid={"agent-env-new-value-" + id}
            type="password"
            autoComplete="new-password"
            spellCheck={false}
            aria-label={t.account.launchEnvValuePlaceholder}
            placeholder={t.account.launchEnvValuePlaceholder}
            value={newValue}
            onChange={(e) => setNewValue(e.target.value)}
            onKeyDown={submitKeys(addEnv, () => setNewValue(""))}
          />
          <button
            type="button"
            className="provider-card-action provider-card-action-sm"
            data-testid={"agent-env-add-" + id}
            disabled={!newName.trim() || !newValue}
            onClick={addEnv}
          >
            {t.account.launchEnvAdd}
          </button>
        </div>
        {errorOf("env")}
      </div>
      <p className="agent-cfg-note">{t.account.launchCustomNote}</p>
    </div>
  );
}
