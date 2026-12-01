// 权限档的统一叫法（2026-12-01 用户要求：各家权限档的名字和说明都要一致）。
// 各家各档先归到同一套档里，名字和说明按档只写一次（zh.ts / en.ts 各一份），设置页、新建页、
// 对话页都从同一张表取，不再逐家照 CLI 原文写说明。CLI 原名仍在菜单行尾小字。

export type PermissionTier = "ask" | "acceptEdits" | "auto" | "fullAccess" | "plan" | "readOnly" | "codexOwn";

/** 各家启动选项里的权限档归到哪一档。键是「启动选项 id.档位 id」，各家之间不重名。 */
export const PERMISSION_TIER_OF: Readonly<Record<string, PermissionTier>> = {
  // Claude Code（--permission-mode）
  "permission.default": "ask",
  "permission.plan": "plan",
  "permission.acceptEdits": "acceptEdits",
  "permission.bypassPermissions": "fullAccess",
  // Kimi：Always Ask / Ask When Needed（--yolo）/ Never Ask（--auto）
  "permission.manual": "ask",
  "permission.yolo": "auto",
  "permission.auto": "fullAccess",
  // Codex
  "approval.default": "codexOwn",
  "approval.readOnly": "readOnly",
  "approval.ask": "ask",
  "approval.approveForMe": "auto",
  "approval.yolo": "fullAccess",
  // Antigravity（--mode）
  "approval.auto": "auto",
  "approval.accept-edits": "acceptEdits",
  "approval.plan": "plan",
};

/** 按上表把每档的文字展开成「启动选项.档位」→ 文字。 */
export function byChoice(text: Readonly<Record<PermissionTier, string>>): Record<string, string> {
  return Object.fromEntries(Object.entries(PERMISSION_TIER_OF).map(([key, tier]) => [key, text[tier]]));
}
