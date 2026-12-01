// 权限档的统一叫法（2026-12-01 用户要求：各家权限档的名字一致，参考 Orca，菜单里不写解释）。
// 各家各档先归到同一套档里，名字按档只写一次（zh.ts / en.ts 的 permissionTier），设置页、新建页、
// 对话页都从这里取。CLI 原名仍在菜单行尾小字。

export type PermissionTier = "ask" | "acceptEdits" | "auto" | "fullAccess" | "plan" | "readOnly" | "claudeOwn" | "codexOwn";

/** 各家权限档归到哪一档。键是插件给每档声明的说明键（`<agent>.<启动选项>.<档位>`），带 agent 前缀，
 *  所以 Claude 的 auto（替我批准）和 Kimi 的 auto（Never Ask，完全访问）不会混。 */
export const PERMISSION_TIER_OF: Readonly<Record<string, PermissionTier>> = {
  // Claude Code（--permission-mode）。default 是显式的「请求批准」；own 不带参数，跟 Claude 自己的配置。
  "claude.permission.default": "ask",
  "claude.permission.acceptEdits": "acceptEdits",
  "claude.permission.auto": "auto",
  "claude.permission.bypassPermissions": "fullAccess",
  "claude.permission.plan": "plan",
  "claude.permission.own": "claudeOwn",
  // Kimi：Always Ask / Ask When Needed（--yolo）/ Never Ask（--auto）
  "kimi.permission.manual": "ask",
  "kimi.permission.yolo": "auto",
  "kimi.permission.auto": "fullAccess",
  // Codex
  "codex.approval.default": "codexOwn",
  "codex.approval.readOnly": "readOnly",
  "codex.approval.ask": "ask",
  "codex.approval.approveForMe": "auto",
  "codex.approval.yolo": "fullAccess",
  // Antigravity（--mode）
  "antigravity.approval.auto": "auto",
  "antigravity.approval.acceptEdits": "acceptEdits",
  "antigravity.approval.plan": "plan",
};

/** 这一档的统一名字；不是权限档（模型、工作模式……）返回 undefined，调用方照旧取别的文案。 */
export function permissionTierName(
  names: Readonly<Record<PermissionTier, string>>,
  choice: { desc: string | null },
): string | undefined {
  const tier = choice.desc ? PERMISSION_TIER_OF[choice.desc] : undefined;
  return tier ? names[tier] : undefined;
}
