import { useMemo } from "react";
import { leadTabLink, type LeadTabLink } from "../../views/chat/DockWork";
import { useLeadTask, type LeadTaskState } from "../../views/chat/LeadPanel";
import type { PanelState } from "../../views/chat/panelTabs";

export type SessionLead = {
  /** 会话的 Lead 任务（停靠区与面板 Lead 页签共用这一份）。 */
  leadState: LeadTaskState;
  /** 面板里 Lead 页签的状态与「在侧边面板打开」入口；手机为 null。 */
  leadTab: LeadTabLink | null;
};

/**
 * Lead 任务在这里取一次，停靠区（DockWork）、对话会话页和侧边面板的 Lead 页签共用：两边各自轮询的话，
 * 一边作答后另一边要等下一拍才对上。只在用得着时取（对话视图，或面板里开着 Lead 页签），
 * 和原先「停靠区挂着才轮询」一致，终端视图下不白拉。
 * 手机远程页没有右侧面板：页签状态一概不认，停靠区保持原样、不出「在侧边面板打开」。
 */
export function useSessionLead({ sessionId, cwd, ccSessionId, chatShown, panelState, panelVisible, openLeadTab }: {
  sessionId: number;
  /** 会话目录（取 Lead 任务的依据）。 */
  cwd: string | null;
  /** 会话的 agent 会话号；undefined = history 还没回。 */
  ccSessionId: string | null | undefined;
  /** 对话视图正显示。 */
  chatShown: boolean;
  panelState: PanelState;
  /** 面板此刻是否真的显示（页面盖住时为 false）。 */
  panelVisible: boolean;
  openLeadTab: () => void;
}): SessionLead {
  const leadTab = useMemo(() => leadTabLink(panelState, panelVisible, openLeadTab), [panelState, panelVisible, openLeadTab]);
  const leadTabOpen = !!leadTab?.open;
  const [leadTaskNow, leadRefresh, leadFailure] = useLeadTask(
    sessionId !== 0 && (chatShown || leadTabOpen) ? cwd : null,
    ccSessionId,
  );
  const leadState = useMemo<LeadTaskState>(() => ({ task: leadTaskNow, refresh: leadRefresh, failure: leadFailure }), [leadTaskNow, leadRefresh, leadFailure]);
  return { leadState, leadTab };
}
