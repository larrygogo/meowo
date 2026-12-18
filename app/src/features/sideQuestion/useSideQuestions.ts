import { useCallback, useRef } from "react";
import { managedTerminalScreen, writeManagedTerminal } from "../../api";
import type { SideQuestion } from "../../generated/contracts/SideQuestion";
import { readSideAnswer, sideQuestionText } from "../../views/chat/sideQuestion";
import { NO_SESSION_SCOPE, useSessionState, type SessionScope } from "../../views/chat/sessionScope";

/** 一张侧问卡：answer=null 还在答；failed=true 没读到（覆盖层已关，终端上也找不回来）。 */
export type SideAnswer = { id: number; question: string; answer: string | null; failed?: boolean };

export type SideQuestions = ReturnType<typeof useSideQuestions>;

/**
 * 侧问（对照 Kimi「侧边聊天」）的问答卡：答案只在 CLI 屏幕覆盖层上、不进 transcript，
 * 读下来挂在 composer 上方。只存本页内存，换会话即清（Kimi 同样「关闭后对话无法恢复」）：传了 scope 就登记在它上面，
 * 由装配层的 scope.reset() 归零；clear 留给要手动清的地方。
 */
export function useSideQuestions(scope: SessionScope = NO_SESSION_SCOPE) {
  const [answers, setAnswers] = useSessionState<SideAnswer[]>(scope, () => []);
  const seqRef = useRef(0);
  /// 问题已写进终端：挂一张「正在回答」的卡，返回它的编号。
  const start = useCallback((question: string) => {
    seqRef.current += 1;
    const id = seqRef.current;
    setAnswers((prev) => [...prev, { id, question, answer: null }]);
    return id;
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 会话级状态（sessionScope 的 useSessionState / useSessionRef）的 setter 与 ref 引用稳定，依赖同原来
  }, []);
  /// 读完了：answer=null 记为没读到。
  const settle = useCallback((id: number, answer: string | null) => {
    setAnswers((prev) => prev.map((entry) => entry.id === id ? { ...entry, answer: answer ?? "", failed: answer === null } : entry));
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 会话级状态（sessionScope 的 useSessionState / useSessionRef）的 setter 与 ref 引用稳定，依赖同原来
  }, []);
  const remove = useCallback((id: number) => {
    setAnswers((prev) => prev.filter((item) => item.id !== id));
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 会话级状态（sessionScope 的 useSessionState / useSessionRef）的 setter 与 ref 引用稳定，依赖同原来
  }, []);
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 会话级状态（sessionScope 的 useSessionState / useSessionRef）的 setter 与 ref 引用稳定，依赖同原来
  const clear = useCallback(() => setAnswers([]), []);
  return { answers, start, settle, remove, clear };
}

/// 这句草稿是不是侧问（`<command> <问题>`）。带附件、后台会话（没有可读的屏幕）不算。
export function sideQuestionRequest(
  spec: SideQuestion | null | undefined,
  bare: string,
  { attachments, background }: { attachments: number; background: boolean },
): { spec: SideQuestion; question: string } | null {
  const question = spec && attachments === 0 && !background ? sideQuestionText(bare, spec) : null;
  return spec && question ? { spec, question } : null;
}

/**
 * 侧问 `/btw <问题>`：裸发出去答案只出现在终端覆盖层，对话页一片空白，覆盖层还会吞掉
 * 下一条消息的按键。改走侧问通道：写进终端 → 挂卡片 → 读下答案 → 收起覆盖层。运行中也可以问——
 * 这正是它的用处（2.1.314 实测：主任务照跑，侧问单独作答）。
 * 装配层把它放进 withSendGuard 里跑（占用、接管、残图这些写终端前的检查都在那边）；返回值同 body。
 */
export async function askSideQuestion({
  sessionId, request, side, leaveSubagentView, tidy, submit, onSubmitted, isCurrent,
  screen = () => managedTerminalScreen(sessionId),
  write = (data) => writeManagedTerminal(sessionId, data),
}: {
  sessionId: number;
  request: { spec: SideQuestion; question: string };
  side: Pick<SideQuestions, "start" | "settle">;
  /** 终端停在子代理视图时先切回主会话；切不回返回 false。 */
  leaveSubagentView: () => Promise<boolean>;
  /** 写终端前收拾它的输入框（见 chat/nativeDraft）。 */
  tidy: () => Promise<unknown>;
  /** 把这一行写进终端并提交。 */
  submit: (text: string) => Promise<void>;
  /** 写进去了：清掉输入框里这句。 */
  onSubmitted: () => void;
  /** 发起会话仍在眼前：切走了答案不落到别的会话的卡上。 */
  isCurrent: () => boolean;
  screen?: () => Promise<string[] | null>;
  write?: (data: string) => Promise<void>;
}): Promise<boolean> {
  const { spec, question } = request;
  if (!await leaveSubagentView()) return false;
  await tidy();
  await submit(`${spec.command} ${question}`);
  onSubmitted();
  const id = side.start(question);
  const answer = await readSideAnswer({ screen, write }, spec);
  if (!isCurrent()) return false;
  side.settle(id, answer);
  return true;
}
