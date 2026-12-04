import type { Settings } from "../api";

/** 新建会话用哪种界面：对话（结构化协议）或 CLI（CLI 原生终端）。 */
export type SessionSurface = "chat" | "terminal";

const valid = (value: string | undefined | null): value is SessionSurface => value === "chat" || value === "terminal";

/** 全局默认。老设置缺这个键 → 对话（2026-12-04 用户决定默认对话；Orca 的 agentDefaultSurface 默认 terminal，这里偏离）。 */
export function globalSurface(settings: Pick<Settings, "agent_default_ui"> | null | undefined): SessionSurface {
  return settings?.agent_default_ui === "terminal" ? "terminal" : "chat";
}

/**
 * 这家新建会话默认用哪种界面：这家单独选的 > 全局默认。不支持对话的那家永远是 CLI。
 * 与后端 acp::session::surface_of 同一套规则（后端另外再看新建时临时选的那一项）。
 */
export function agentSurface(
  settings: Pick<Settings, "agent_default_ui" | "agent_ui"> | null | undefined,
  agentId: string,
  supportsChat: boolean,
): SessionSurface {
  if (!supportsChat) return "terminal";
  const own = settings?.agent_ui?.[agentId];
  return valid(own) ? own : globalSurface(settings);
}

/**
 * 设置里给某家选一种界面后的 agent_ui：和全局默认一样就去掉这家的键（之后跟着全局默认走），
 * 不一样才记下来。这样改全局默认时，没单独改过的那几家会一起变。
 */
export function withAgentSurface(
  settings: Pick<Settings, "agent_default_ui" | "agent_ui"> | null | undefined,
  agentId: string,
  surface: SessionSurface,
): Record<string, string> {
  const rest = { ...(settings?.agent_ui ?? {}) };
  if (surface === globalSurface(settings)) delete rest[agentId];
  else rest[agentId] = surface;
  return rest;
}

/** 已装版本够不够对话界面的最低版本。没有下限、或读不出版本时算够（后端同一规则：
 *  `meowo_agent::acp::chat_version_ok`，不因探测失败挡掉）。 */
export function chatVersionOk(min: string | null | undefined, installed: string | null | undefined): boolean {
  const parse = (raw: string | null | undefined) => raw?.match(/(\d+)\.(\d+)\.(\d+)/)?.slice(1, 4).map(Number);
  const floor = parse(min);
  const have = parse(installed);
  if (!floor || !have) return true;
  for (let i = 0; i < 3; i++) if (have[i] !== floor[i]) return have[i] > floor[i];
  return true;
}
