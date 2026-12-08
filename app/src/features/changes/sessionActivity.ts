import { useMemo } from "react";
import type { ChatItem } from "../../api";
import { journalTurnCalls, type journalCalls } from "../../views/chatsession/journalFacts";
import { sessionTouchedPaths, touchedPathsOfCalls } from "../../views/chat/gitDiff";

const NO_PATHS: readonly string[] = [];

type JournalSteps = ReturnType<typeof journalCalls>;
type JournalList = Parameters<typeof journalTurnCalls>[0];

export type SessionActivity = {
  /** 本会话编辑工具碰过的文件（绝对路径），「只看本会话改的」的依据。 */
  touchedPaths: readonly string[];
  /** 最近一轮（最后一条用户消息之后）碰过的文件。 */
  turnTouchedPaths: readonly string[];
  /** touchedPaths 拼成的稳定键（拉多仓库清单时作参数，内容不变就不触发重拉）。 */
  touchedKey: string;
  /** 会话最近的命令文本（\u0001 分隔），后端按命令里出现的路径认 worktree。 */
  commandsKey: string;
};

/**
 * 从对话记录里提取「更改」面板要的会话活动：碰过哪些文件、最近跑过哪些命令。
 * 对话页（journal）与旧时间线（items）两种数据源口径一致。结果都按拼接键稳住引用：
 * items 每轮轮询都换新数组，不稳住的话 memo 的面板每帧重渲染。
 * 只算已加载的这段时间线：很早以前改过、还没翻到的那部分历史不在里面。
 */
export function useSessionActivity(
  journalSteps: JournalSteps | null,
  journalList: JournalList | null,
  items: readonly ChatItem[],
  cwd: string | null,
): SessionActivity {
  const touchedKey = useMemo(
    () => (journalSteps ? touchedPathsOfCalls(journalSteps.map((step) => step.call), cwd) : sessionTouchedPaths(items, cwd)).join("\0"),
    [journalSteps, items, cwd],
  );
  const touchedPaths = useMemo(() => (touchedKey ? touchedKey.split("\0") : NO_PATHS), [touchedKey]);
  // 「本轮」= 最后一条用户消息之后（对照 Kimi 的「本轮改动」）：跑着时是当前这轮，停下后是
  // 刚答完的那轮。回答「它刚才改了什么」，不必在整个会话的改动里自己挑。
  const turnTouchedKey = useMemo(() => {
    if (journalList) return touchedPathsOfCalls(journalTurnCalls(journalList).map((step) => step.call), cwd).join("\0");
    let start = items.length;
    while (start > 0 && items[start - 1].type !== "user_text") start -= 1;
    return sessionTouchedPaths(items.slice(start), cwd).join("\0");
  }, [journalList, items, cwd]);
  const turnTouchedPaths = useMemo(() => (turnTouchedKey ? turnTouchedKey.split("\0") : NO_PATHS), [turnTouchedKey]);
  // 会话最近的命令文本（用户要求 2026-11-09）：agent 常 cd 进 worktree 用命令干活，编辑工具一次没碰过，
  // 只认编辑记录就看不到这个 worktree。后端按命令里出现的路径认（绝对 / 相对 / Git Bash 写法）。
  const commandsKey = useMemo(() => {
    const out: string[] = [];
    if (journalSteps) {
      for (let i = journalSteps.length - 1; i >= 0 && out.length < 300; i--) {
        const detail = journalSteps[i].call.detail;
        if (detail?.kind === "command" && detail.command) out.push(detail.command.slice(0, 4096));
      }
      return out.reverse().join("\u0001");
    }
    for (let i = items.length - 1; i >= 0 && out.length < 300; i--) {
      const item = items[i];
      if (item.type === "tool_use" && item.detail?.kind === "command" && item.detail.command) out.push(item.detail.command.slice(0, 4096));
    }
    return out.reverse().join("\u0001");
  }, [journalSteps, items]);
  return { touchedPaths, turnTouchedPaths, touchedKey, commandsKey };
}
