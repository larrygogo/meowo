/// 输入框底栏贡献：模式胶囊、上下文圆环、模型按钮。组件与 props 原样，只是由这里交给底栏插槽摆放。
/// 对话会话的这三样是一整块 ChatSettingsBar（生效路径走宿主，见它的文件头），作为一项贡献。
import type { ComponentProps } from "react";
import type { useT } from "../../i18n";
import { ContextMeter } from "../../views/chat/ContextMeter";
import { ChatSettingsBar } from "../../views/chatsession/ChatSettingsBar";
import type { ToolbarItem } from "../toolbarSlot/types";
import { ModelSelect, type ModelSelectProps } from "./ModelSelect";
import { ModeSwitcher, type ModeSwitcherProps } from "./ModeSwitcher";

type T = ReturnType<typeof useT>;

/** 模式胶囊（权限 / 协作模式 / 计划开关 / Agent）与菜单。 */
export function modeSwitcherComposeItem(props: ModeSwitcherProps): ToolbarItem {
  return { id: "mode", group: "2_mode", order: 10, when: true, collapse: null, render: () => <ModeSwitcher {...props} /> };
}

/** 上下文圆环。这家 CLI 不上报上下文（后端声明）时 pct=null：圆环留在原位置灰并说明，不整个消失。
 *  账号额度照 Orca 的分工在窗口底部状态条（ChatStatusBar），圆环只管上下文。 */
export function contextMeterComposeItem({ show, pct, window, t }: { show: boolean; pct: number | null; window: number | null; t: T }): ToolbarItem {
  return {
    id: "context", group: "3_model", order: 10, when: show, collapse: null,
    render: () => <ContextMeter pct={pct} window={window} t={t} />,
  };
}

/** 模型按钮与就地模型菜单。 */
export function modelSelectComposeItem(props: ModelSelectProps): ToolbarItem {
  return { id: "model", group: "3_model", order: 20, when: true, collapse: null, render: () => <ModelSelect {...props} /> };
}

/** 对话会话底栏的模式、上下文、模型（ChatSettingsBar 渲染成一组平级元素，不加包裹，摆在 ＋ 与发送钮之间）。 */
export function chatSettingsComposeItem(props: ComponentProps<typeof ChatSettingsBar>): ToolbarItem {
  return { id: "settings", group: "2_mode", order: 10, when: true, collapse: null, render: () => <ChatSettingsBar {...props} /> };
}
