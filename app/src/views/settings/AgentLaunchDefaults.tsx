// 设置 › Agent 展开行里的「新会话默认」：这一家声明的启动选项（模型、权限、审批……）逐项一行，
// 左边灰标签、右边下拉。和新建会话页读写同一份记忆（useNewSessionForm 的 meowo-launch-selections）：
// 这里改了，下次新建就预选它；新建页里临时改的也会记回来。
import { useEffect, useState } from "react";
import { agentModelCatalog, type AgentDescriptor, type LaunchChoice, type LaunchOption, type ModelCatalogEntry } from "../../api";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { ALL_AGENTS_TIERS, permissionTierSection, type AllAgentsTier, type PermissionTier } from "../../i18n/permissionTiers";
import { launchChoiceName, launchChoiceSub, launchChoiceTier, withModelCatalog } from "../chat/modeChoices";
import { permissionTierGlyph } from "../chat/modeIcon";
import { Dropdown } from "../menu";
import { agentPermissionOption, inheritedChoice, loadAllAgentsTier, saveAllAgentsTier } from "../permissionDefault";
import { loadStoredOpts, saveStoredOpts } from "../useNewSessionForm";

/** 权限下拉里「与所有 agent 相同」那一项的值（不是任何一档的 id）。 */
const FOLLOW_ALL = "__all__";

const tierIcon = (tier: PermissionTier | undefined) => (tier ? <Icon glyph={permissionTierGlyph(tier)} size={14} /> : undefined);

/** 跟全局时这家实际落在哪一档：全局那档它有就是那档；没有（或全局是「各 agent 自己的设置」）就是
 *  它自己的设置那档，没有那档的（Kimi）是它的默认档。和新建会话实际传的参数一致。 */
function followedChoice(option: LaunchOption, tier: AllAgentsTier): LaunchChoice | undefined {
  return inheritedChoice(option, tier)
    ?? option.choices.find((choice) => { const own = launchChoiceTier(choice); return own === "claudeOwn" || own === "codexOwn"; })
    ?? option.choices.find((choice) => choice.id === option.default);
}

/** 只在会话里切换、新建时不给选的（Codex 的协作模式）不列。 */
export function launchDefaultOptions(agent: AgentDescriptor) {
  return (agent.launch_options ?? []).filter((option) => !option.in_session_only);
}

/** 权限 / 审批这一栏改成了非默认档时，名单行上挂的徽章（和新建页的选项同名）；没改过返回 null。 */
export function permissionBadge(agent: AgentDescriptor, t: ReturnType<typeof useT>): { label: string; risky: boolean } | null {
  const option = agentPermissionOption(agent);
  if (!option) return null;
  // 单独设过的档，没设过就是跟全局得来的那档。
  const picked = loadStoredOpts()[agent.id]?.[option.id] ?? inheritedChoice(option)?.id;
  if (!picked || picked === option.default) return null;
  const choice = option.choices.find((c) => c.id === picked);
  if (!choice) return null;
  return { label: launchChoiceName(t, option, choice), risky: choice.risk };
}

/** 设置 › Agent 名单上方：所有 agent 共用的权限（照 Orca）。改了以后没单独设过的 agent 都跟着变。 */
export function AllAgentsPermission({ onChange }: { onChange?: () => void }) {
  const t = useT();
  const [tier, setTier] = useState(loadAllAgentsTier);
  return (
    // 套 .row-card：设置搜索只在卡片里找行，卡片外的散行搜索时会被藏掉。
    <div className="row-card agent-perm-all" data-testid="agent-permission-all"><div className="row">
      <div className="row-text">
        <div className="row-label">{t.account.permissionAll}</div>
        <div className="row-desc">{t.account.permissionAllHint}</div>
      </div>
      <Dropdown
        value={tier}
        options={ALL_AGENTS_TIERS.map((value) => {
          const named: PermissionTier = value === "own" ? "claudeOwn" : value;
          return {
            value,
            label: value === "own" ? t.account.permissionEachOwn : t.newSession.permissionTier[value],
            icon: tierIcon(named),
            risky: value === "fullAccess",
            section: permissionTierSection(named),
          };
        })}
        onChange={(value) => {
          setTier(value);
          saveAllAgentsTier(value);
          onChange?.();
        }}
      />
    </div></div>
  );
}

export function AgentLaunchDefaults({ agent, onChange }: { agent: AgentDescriptor; onChange?: () => void }) {
  const t = useT();
  const [stored, setStored] = useState(() => loadStoredOpts()[agent.id] ?? {});
  useEffect(() => setStored(loadStoredOpts()[agent.id] ?? {}), [agent.id]);
  // 有静态模型栏的（claude）问 CLI 要它 /model 菜单里的清单，下拉照它列（withModelCatalog）。
  const hasModel = launchDefaultOptions(agent).some((option) => option.id === "model");
  const [catalog, setCatalog] = useState<ModelCatalogEntry[]>([]);
  useEffect(() => {
    setCatalog([]);
    if (!hasModel) return;
    let cancelled = false;
    agentModelCatalog(agent.id).then((models) => { if (!cancelled) setCatalog(models); }).catch(() => {});
    return () => { cancelled = true; };
  }, [agent.id, hasModel]);
  const options = launchDefaultOptions(agent).map((option) => withModelCatalog(option, catalog, stored[option.id]));
  if (options.length === 0) return null;
  return (
    <div className="agent-cfg" data-testid={"agent-launch-defaults-" + agent.id}>
      {options.map((option) => {
        const label = t.newSession.launchOption[option.id] ?? option.id;
        const permission = option.id === agentPermissionOption(agent)?.id;
        // 权限栏照 Orca：第一项「与所有 agent 相同 · 那一档」，分隔线后是各档（统一图标），
        // 「使用 X 自己的设置」单独一区放最后。没单独设过 = 跟全局。
        const followed = permission ? followedChoice(option, loadAllAgentsTier()) : undefined;
        const followItem = permission ? [{
          value: FOLLOW_ALL,
          prefix: t.account.permissionSameAsAll + " ·",
          label: followed ? launchChoiceName(t, option, followed) : "",
          icon: followed ? tierIcon(launchChoiceTier(followed)) : undefined,
          risky: followed?.risk ?? false,
          section: -1,
        }] : [];
        return (
          <div className="row agent-cfg-row" key={option.id}>
            <div className="row-text">
              <div className="row-label">{label}</div>
            </div>
            <Dropdown
              value={stored[option.id] ?? (permission ? FOLLOW_ALL : option.default)}
              options={[...followItem, ...option.choices.map((choice) => {
                const tier = launchChoiceTier(choice);
                return {
                  value: choice.id,
                  label: launchChoiceName(t, option, choice),
                  risky: choice.risk,
                  sub: launchChoiceSub(t, option, choice),
                  icon: tierIcon(tier),
                  section: tier ? permissionTierSection(tier) : undefined,
                };
              })]}
              onChange={(value) => {
                const next = { ...stored, [option.id]: value };
                if (value === FOLLOW_ALL) delete next[option.id];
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
