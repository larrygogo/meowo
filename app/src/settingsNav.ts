import { invoke } from "@tauri-apps/api/core";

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
    void invoke("open_settings").catch(() => {});
  }
}

/// 打开应用内设置页并落到指定分区。
export function openSettingsAt(section: string): void {
  openSettings(section);
}
