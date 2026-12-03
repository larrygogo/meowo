// 会话能力：会话窗按「这个会话能做什么」决定行为，不按「它是哪种会话」分支。
// 思路取自 Orca 适配器声明能力、界面只读能力的做法（MIT）。现在有两种会话形态：
// - 终端会话：底下是 CLI 的 TUI 进程，发消息、切设置、斜杠命令都通过终端
// - 对话会话：宿主经协议驱动 Agent（stream-json / app-server / ACP），没有终端画面
// 以后多一种形态（比如只读的后台会话），只在 sessionCapabilities 里给出它的一组取值。

import type { ChatHistory } from "../../api";

export type SessionCapabilities = {
  /** 会话底下有终端进程：能切到终端画面、按键写进终端、切换设置要重启进程、CLI 的菜单命令可用。 */
  terminal: boolean;
  /** 切模型、模式、思考档由宿主执行（协议请求当场切，或写存档下次打开生效），不经 CLI 菜单、不改 CLI 默认配置；
   *  底栏按存档 + Agent 上报的模式显示。 */
  settingsViaHost: boolean;
};

/** 历史还没取到（null）时按终端会话算：那时窗口还在认领，什么都还没开始。 */
export function sessionCapabilities(history: Pick<ChatHistory, "acp" | "chatSession"> | null | undefined): SessionCapabilities {
  const hostDriven = history?.acp === true || history?.chatSession === true;
  return {
    terminal: !hostDriven,
    settingsViaHost: hostDriven,
  };
}
