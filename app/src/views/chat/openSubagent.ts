/// 从别处（停靠栏的子任务面板）打开对话里某张子任务卡的详情。
/// 详情页 / 就地展开的状态都在 SubagentBlock 里，这里只发一个带调用 id 的事件让那张卡自己打开，
/// 不另做一套详情（2026-12-05 用户：「这个面板里的子任务能不能点一下也能进入看详情」）。
/// 返回有没有卡接手：卡不在当前时间线里（被分页收起、或是续上的调用没有对应卡）时为 false。
export const OPEN_SUBAGENT_EVENT = "meowo:open-subagent";

export type OpenSubagentDetail = { id: string; handled: boolean };

export function requestOpenSubagent(id: string): boolean {
  const detail: OpenSubagentDetail = { id, handled: false };
  window.dispatchEvent(new CustomEvent<OpenSubagentDetail>(OPEN_SUBAGENT_EVENT, { detail }));
  return detail.handled;
}
