/** 对照工具在对话页上的统一名字（五家插件都换成这个形态，见 meowo-agent images.rs canonical_meowo_tool）。 */
export const COMPARE_TOOL = "mcp__meowo__compare_images";
/** 「点一个」方案卡（offer_choices）。 */
export const CHOICES_TOOL = "mcp__meowo__offer_choices";
/** 交文件（send_file）与主动提醒（notify_user）。 */
export const FILE_TOOL = "mcp__meowo__send_file";
export const NOTIFY_TOOL = "mcp__meowo__notify_user";
/** 小表单（ask_form）。 */
export const FORM_TOOL = "mcp__meowo__ask_form";
/** HTML 视图卡（show_html）。 */
export const VIEW_TOOL = "mcp__meowo__show_html";
/** 工作区「事项」工具（add_item / update_item / finish_item）。 */
export const ADD_ITEM_TOOL = "mcp__meowo__add_item";
export const UPDATE_ITEM_TOOL = "mcp__meowo__update_item";
export const FINISH_ITEM_TOOL = "mcp__meowo__finish_item";
/** 可复制文案卡（show_copyable）。 */
export const COPY_TOOL = "mcp__meowo__show_copyable";
/** Agent 自己更新的计划（日志里 presentation=plan 的条目，前端和手机页都换成这个名字）。 */
export const PLAN_NOTE_TOOL = "update_plan";

/// 带正文的计划条目：是写给人看的计划，不是一次命令。排在正文里画成计划卡，不进过程块。
/// 之前当普通工具行画，终端图标加两行「（无输出）」，正文只能去底栏面板看（redteam-7 N17）。
export function isPlanNote(item: { name: string; plan?: string | null }): boolean {
  return item.name === PLAN_NOTE_TOOL && !!item.plan?.trim();
}

export function isItemTool(item: { name: string }): boolean {
  return item.name === ADD_ITEM_TOOL || item.name === UPDATE_ITEM_TOOL || item.name === FINISH_ITEM_TOOL;
}

/// 说给人看的消息卡（发图、改前改后对照、方案卡、交文件、提醒、表单、视图卡、可复制卡）：排在正文里，不收进过程块，运行条不露工具原名。
export function isImageMessage(item: { kind: string; name: string }): boolean {
  return item.kind === "image" || item.name === COMPARE_TOOL || item.name === CHOICES_TOOL || item.name === FILE_TOOL || item.name === NOTIFY_TOOL || item.name === FORM_TOOL || item.name === VIEW_TOOL || item.name === COPY_TOOL || isItemTool(item);
}

export function isViewTool(item: { name: string }): boolean {
  return item.name === VIEW_TOOL;
}

export function isCopyTool(item: { name: string }): boolean {
  return item.name === COPY_TOOL;
}

export function isFileTool(item: { name: string }): boolean {
  return item.name === FILE_TOOL;
}

export function isNotifyTool(item: { name: string }): boolean {
  return item.name === NOTIFY_TOOL;
}

export function isCompareTool(item: { name: string }): boolean {
  return item.name === COMPARE_TOOL;
}

export function isChoicesTool(item: { name: string }): boolean {
  return item.name === CHOICES_TOOL;
}

export function isFormTool(item: { name: string }): boolean {
  return item.name === FORM_TOOL;
}
