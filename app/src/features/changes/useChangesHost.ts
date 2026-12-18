import { useMemo, useRef, type MutableRefObject } from "react";
import type { ChatItem } from "../../api";
import { journalRecentTexts, type journalCalls } from "../../views/chatsession/journalFacts";
import type { JournalItem } from "../../generated/contracts/JournalItem";
import { localUrlsIn } from "../../views/chat/localUrls";
import type { PanelState } from "../../views/chat/panelTabs";
import { useSessionActivity } from "./sessionActivity";
import { useSessionChanges, type SessionChanges } from "./useSessionChanges";
import { useReviewComments, type ReviewComments } from "./useReviewComments";

const NO_URLS: readonly string[] = [];

export type ChangesHost = {
  /** 「更改」的数据层（摘要、多仓库清单、选中仓库、轮询），见 useSessionChanges。 */
  changes: SessionChanges;
  /** 改动面板的行评论（按会话攒着）。 */
  reviewComments: ReviewComments;
  /** 本会话 / 本轮编辑工具碰过的文件。 */
  touchedPaths: readonly string[];
  turnTouchedPaths: readonly string[];
  /** 浏览器起始页的建议地址。 */
  browserSuggestions: readonly string[];
  /** 当前是否 Git 仓库（按 effectiveSummary），每次渲染更新；给快捷键回调在按下那一刻读。 */
  isRepoRef: MutableRefObject<boolean>;
};

/**
 * 右侧面板「更改」背后的会话数据装配：行评论、会话活动、浏览器建议地址、git 摘要与多仓库清单。
 * 标题栏、欢迎面板、命令面板、ReviewBar 和两种面板外壳都读这一份。
 */
export function useChangesHost({ sessionId, cwd, liveCwd, journalSteps, journalList, items, panelState }: {
  sessionId: number;
  /** 会话目录（目录已删时仍是原路径）：认「本会话改过的文件」用。 */
  cwd: string | null;
  /** 目录还在时的会话目录；目录已删时为 null，什么都不拉。 */
  liveCwd: string | null;
  journalSteps: ReturnType<typeof journalCalls> | null;
  journalList: readonly JournalItem[] | null;
  items: readonly ChatItem[];
  panelState: PanelState;
}): ChangesHost {
  // 改动面板的行评论（按会话攒着，见 useReviewComments）。
  const reviewComments = useReviewComments(sessionId, liveCwd);
  // 「只看本会话 / 本轮改的」与多仓库识别的依据（见 sessionActivity）。
  const { touchedPaths, turnTouchedPaths, touchedKey, commandsKey } = useSessionActivity(journalSteps, journalList, items, cwd);
  // 浏览器起始页的建议地址：最近 200 条里出现过的本机地址。拼成字符串当键，
  // 每轮轮询 items 换新引用时不让面板跟着重渲染。
  const browserSuggestionKey = useMemo(() => {
    if (journalList) return localUrlsIn(journalRecentTexts(journalList)).join("\n");
    const texts: string[] = [];
    for (const item of items.slice(-200)) {
      if (item.type === "user_text" || item.type === "assistant_text" || item.type === "tool_result") texts.push(item.text);
    }
    return localUrlsIn(texts).join("\n");
  }, [journalList, items]);
  const browserSuggestions = useMemo(() => (browserSuggestionKey ? browserSuggestionKey.split("\n") : NO_URLS), [browserSuggestionKey]);
  // 「更改」的数据层：git 摘要、多仓库清单、选中仓库、轮询（见 useSessionChanges）。
  // 「更改」「文件」共用选中仓库；标题栏、欢迎面板、命令面板都读这一份。
  const diffTabShown = panelState.visible && panelState.tabs.some((tab) => tab.key === panelState.active && tab.type === "diff");
  const changes = useSessionChanges({ sessionId, cwd: liveCwd, touchedKey, commandsKey, panelVisible: panelState.visible, diffTabShown });
  // 面板快捷键（Ctrl+Shift+G）按下那一刻读：按 effectiveSummary 每帧更新。
  const isRepoRef = useRef(false);
  isRepoRef.current = !!changes.effectiveSummary?.isRepo;
  return { changes, reviewComments, touchedPaths, turnTouchedPaths, browserSuggestions, isRepoRef };
}
