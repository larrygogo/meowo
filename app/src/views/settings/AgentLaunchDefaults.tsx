// 设置 › Agent 展开行里的「新会话默认」：这一家声明的启动选项（模型、权限、审批……）逐项一行，
// 左边灰标签、右边下拉。和新建会话页读写同一份记忆（useNewSessionForm 的 meowo-launch-selections）：
// 这里改了，下次新建就预选它；新建页里临时改的也会记回来。
import { useEffect, useState } from "react";
import type { AgentDescriptor } from "../../api";
import { useT } from "../../i18n";
import { Dropdown } from "../menu";
import { loadStoredOpts, saveStoredOpts } from "../useNewSessionForm";

/** 只在会话里切换、新建时不给选的（Codex 的协作模式）不列。 */
export function launchDefaultOptions(agent: AgentDescriptor) {
  return (agent.launch_options ?? []).filter((option) => !option.in_session_only);
}

/** 权限 / 审批这一栏改成了非默认档时，名单行上挂的徽章（和新建页的选项同名）；没改过返回 null。 */
export function permissionBadge(agent: AgentDescriptor, t: ReturnType<typeof useT>): { label: string; risky: boolean } | null {
  const option = launchDefaultOptions(agent).find((o) => o.id === "permission" || o.id === "approval");
  if (!option) return null;
  const picked = loadStoredOpts()[agent.id]?.[option.id];
  if (!picked || picked === option.default) return null;
  const choice = option.choices.find((c) => c.id === picked);
  if (!choice) return null;
  return { label: t.newSession.launchChoice[`${option.id}.${choice.id}`] ?? choice.label, risky: choice.risk };
}

export function AgentLaunchDefaults({ agent, onChange }: { agent: AgentDescriptor; onChange?: () => void }) {
  const t = useT();
  const options = launchDefaultOptions(agent);
  const [stored, setStored] = useState(() => loadStoredOpts()[agent.id] ?? {});
  useEffect(() => setStored(loadStoredOpts()[agent.id] ?? {}), [agent.id]);
  if (options.length === 0) return null;
  return (
    <div className="agent-cfg" data-testid={"agent-launch-defaults-" + agent.id}>
      {options.map((option) => {
        const label = t.newSession.launchOption[option.id] ?? option.id;
        return (
          <div className="row agent-cfg-row" key={option.id}>
            <div className="row-text">
              <div className="row-label">{label}</div>
            </div>
            <Dropdown
              value={stored[option.id] ?? option.default}
              options={option.choices.map((choice) => ({
                value: choice.id,
                label: t.newSession.launchChoice[`${option.id}.${choice.id}`] ?? choice.label,
                risky: choice.risk,
                sub: t.newSession.launchChoiceDesc[`${option.id}.${choice.id}`]
                  ?? (choice.risk ? t.newSession.riskyChoiceSub : undefined),
              }))}
              onChange={(value) => {
                const next = { ...stored, [option.id]: value };
                setStored(next);
                saveStoredOpts(agent.id, next);
                onChange?.();
              }}
            />
          </div>
        );
      })}
      <p className="agent-cfg-note">{t.account.rosterLaunchNote(agent.display_name)}</p>
    </div>
  );
}
