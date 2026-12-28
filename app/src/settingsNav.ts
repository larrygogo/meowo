import { openSettingsWindow } from "./api";

/// 设置页记住上次分区用的 localStorage 键（About.tsx 读写）。
export const SETTINGS_SECTION_KEY = "meowo-settings-section";

/// 同窗口内直接切入应用内设置页的自定义事件（ChatWindow 订阅并 preventDefault）。
/// 在对话窗内点击设置入口直接原地切页，无需跨进程 IPC 往返；在灵动岛、引导页等其他窗口
/// 或独立组件单测里没有监听者接管，则回退走后端 open_settings（聚焦/打开对话窗并切到设置页）。
export const OPEN_SETTINGS_EVENT = "meowo:open-settings";

/// 打开应用内设置页（可选指定落点分区）。
/// 远程桥对 open_settings 返 null，调用方在手机上别给这个入口。
export function openSettings(section?: string): void {
  if (section) {
    try { localStorage.setItem(SETTINGS_SECTION_KEY, section); } catch { /* 隐私模式禁写：退回打开上次的分区 */ }
  }
  const event = new CustomEvent<{ section?: string }>(OPEN_SETTINGS_EVENT, {
    detail: { section },
    cancelable: true,
  });
  window.dispatchEvent(event);
  if (!event.defaultPrevented) {
    void openSettingsWindow().catch(() => {});
  }
}

/// 打开应用内设置页并落到指定分区。
export function openSettingsAt(section: string): void {
  openSettings(section);
}

/// 设置 › 账号与用量当前选中哪个 agent 的 localStorage 键（AccountSection 读写）。
export const SETTINGS_AGENT_KEY = "meowo-account-agent";

/// 账号页（AI 提供商账号）打开时要滚到哪一家：只用一次，账号页挂载时取走（见 AccountSection）。
export const SETTINGS_ACCOUNTS_FOCUS_KEY = "meowo-accounts-focus";

/// Agent 页打开时直达「可以安装」分组的一次性信号。
export const SETTINGS_INSTALL_FOCUS_KEY = "meowo-agents-install-focus";

/// 打开账号页并滚到 `agent` 那一家（登录、用量、多账号都在那里）。对话里的 `/usage` 用它。
export function openAgentUsage(agent: string): void {
  try { localStorage.setItem(SETTINGS_ACCOUNTS_FOCUS_KEY, agent); } catch { /* 隐私模式禁写：仍打开账号页 */ }
  openSettingsAt("accounts");
}

/// 打开设置的账号与用量页并选中 `agent`（它没装时卡片上就是安装入口）。设置窗已开着时，
/// AccountSection 订阅 storage 事件跟着切过去。
export function openAgentSettings(agent: string): void {
  try {
    localStorage.removeItem(SETTINGS_INSTALL_FOCUS_KEY);
    localStorage.setItem(SETTINGS_AGENT_KEY, agent);
  } catch { /* 隐私模式禁写：仍打开账号页 */ }
  openSettingsAt("account");
}

/// 打开设置 Agent 页并直达「可以安装」分组（引导页去安装用）。
export function openInstallSettings(): void {
  try { localStorage.setItem(SETTINGS_INSTALL_FOCUS_KEY, "1"); } catch { /* 隐私模式禁写：仍打开 Agent 页 */ }
  openSettingsAt("account");
}
