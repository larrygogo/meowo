// 所有 agent 共用的权限设置（2026-12-01 用户：「好像还有一个全局的权限配置」，参考 Orca 设置 › Agents
// 顶上的「权限」）。每个 agent 默认「与所有智能体相同」，在自己的行里也可以单独设一档。
//
// 存法：全局档单独一个键；单独设过的 agent，把那一档照旧记在启动选择里（meowo-launch-selections
// 的权限栏）。启动选择里没有权限栏 = 跟全局。
import type { AgentDescriptor, LaunchChoice, LaunchOption } from "../api";
import { ALL_AGENTS_TIERS, permissionTierOf, type AllAgentsTier } from "../i18n/permissionTiers";

const ALL_AGENTS_KEY = "meowo-permission-all";
export const LAUNCH_OPTS_KEY = "meowo-launch-selections";
export const LAUNCH_OPTS_V2_KEY = "meowo-launch-selections-v2";

export function loadAllAgentsTier(): AllAgentsTier {
  try {
    const raw = localStorage.getItem(ALL_AGENTS_KEY);
    // 旧版没改过全局权限时也没有这个键。仅在启动选项和迁移记录都不存在时初始化，
    // 这样老用户升级后仍跟随各 Agent 自己的设置，新用户启动过会话后也能保留完全访问。
    if (raw === null && localStorage.getItem(LAUNCH_OPTS_V2_KEY) === null && localStorage.getItem(LAUNCH_OPTS_KEY) === null) {
      localStorage.setItem(ALL_AGENTS_KEY, "fullAccess");
      return "fullAccess";
    }
    return ALL_AGENTS_TIERS.find((tier) => tier === raw) ?? "own";
  } catch {
    return "own";
  }
}

export function saveAllAgentsTier(tier: AllAgentsTier) {
  try {
    localStorage.setItem(ALL_AGENTS_KEY, tier);
  } catch {
    /* 隐私模式禁写：只失去记忆 */
  }
}

/** 这家的权限栏（Claude / Kimi 叫 permission，Codex / Antigravity 叫 approval）。 */
export function permissionOptionOf(options: readonly LaunchOption[] | undefined): LaunchOption | undefined {
  return options?.find((option) => option.id === "permission" || option.id === "approval");
}

export function agentPermissionOption(agent: AgentDescriptor): LaunchOption | undefined {
  return permissionOptionOf((agent.launch_options ?? []).filter((option) => !option.in_session_only));
}

/** 跟全局时这家实际用哪一档。全局选「各智能体自己的设置」、或这家没有对应的档时返回 undefined：
 *  不替它选，照旧由它自己的默认档（含 CLI 配置里的默认）决定。 */
export function inheritedChoice(option: LaunchOption, tier: AllAgentsTier = loadAllAgentsTier()): LaunchChoice | undefined {
  if (tier === "own") return undefined;
  return option.choices.find((choice) => permissionTierOf(choice) === tier);
}

/** 启动选择里补上跟全局的那一档（这家没单独设过权限时）。 */
export function withInheritedPermission(options: readonly LaunchOption[], stored: Record<string, string>): Record<string, string> {
  const option = permissionOptionOf(options);
  if (!option || stored[option.id] !== undefined) return stored;
  const inherited = inheritedChoice(option);
  return inherited ? { ...stored, [option.id]: inherited.id } : stored;
}

/** 记启动选择前去掉跟全局得来的那一档：没单独设过、启动时也没改，就继续跟全局，
 *  不因为启动过一次就变成「单独设过」。 */
export function withoutInheritedPermission(
  options: readonly LaunchOption[],
  opts: Record<string, string>,
  before: Record<string, string>,
): Record<string, string> {
  const option = permissionOptionOf(options);
  if (!option || before[option.id] !== undefined) return opts;
  const inherited = inheritedChoice(option);
  if (opts[option.id] !== undefined && opts[option.id] !== inherited?.id) return opts;
  const next = { ...opts };
  delete next[option.id];
  return next;
}
