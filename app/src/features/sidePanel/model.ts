import type { SessionTasks } from "../delegation/useSessionTasks";
import { useMemo } from "react";
import type { GitDiffSummaryDto, ItemDto, LiveSession, RepoChangesDto } from "../../api";
import type { ItemProgressPanelActions } from "../items/ItemProgressPanel";
import type { ReviewComment } from "../../views/chat/diffComments";
import type { LeadTaskState } from "../../views/chat/LeadPanel";
import { singleRepo } from "../../views/chat/diffShared";
import { useWorkspaces, workspaceOf } from "../../workspaces";
import { workspaceFileRootModel } from "../workspace/fileRoots";

export type SessionItemPanelData = {
  item: ItemDto;
  allItems: readonly ItemDto[];
  sessionMap: ReadonlyMap<number, LiveSession>;
  actions: ItemProgressPanelActions;
};

/**
 * 右侧面板（桌面 SidePanel、手机 RemotePanel）要的会话数据与动作，合成一个对象传进外壳。
 * 外壳只再拿自己的布局参数（宽度、收起、最大化、页签状态）。由 useSessionPanelModel 组装，
 * 每个字段都是稳定引用：面板是 memo 的，折叠时只 display:none 不卸载，ChatWindow 每次击键
 * 都重渲染，字段不稳的话面板里上千行的文件 DOM 每帧都要 reconcile。
 */
export type SessionPanelModel = {
  sessionId: number | null;
  /** 会话目录：文件树与更改都对着它；远程端也用它授权挂载目录和相关仓库。 */
  cwd: string;
  /** 会话目录自己的 git 摘要（不是 effectiveSummary）。 */
  summary: GitDiffSummaryDto | null;
  /** 多仓库「更改」；null = 还没拉到，按 summary 单仓库显示。 */
  repos: readonly RepoChangesDto[] | null;
  /** 「更改」「文件」共用的选中仓库 / 目录（会话开在主目录、改动在 worktree 里时两边一起切，用户要求 2026-11-09）。 */
  selectedRoot: string | null;
  onSelectRoot: (root: string) => void;
  /** git 写操作之后立刻重拉清单。 */
  onChanged: () => void;
  comments: readonly ReviewComment[];
  onAddComment: (comment: Omit<ReviewComment, "id" | "dir">, dir: string) => void;
  onRemoveComment: (id: string) => void;
  /** 本会话编辑工具碰过的文件；空数组 = 认不出，不出过滤开关。 */
  touchedPaths: readonly string[];
  /** 最近一轮碰过的文件。 */
  turnTouchedPaths: readonly string[];
  /** 浏览器起始页的建议地址（桌面面板浏览器用）。 */
  browserSuggestions: readonly string[];
  /** 文件/改动的路径菜单里「添加到对话」。手机没有，不给。 */
  onMention: ((rel: string) => void) | null;
  /** 「更改」失败提示里的「交给 agent」。手机没有，不给。 */
  onInsertPrompt: ((text: string) => void) | null;
  /** diff 详情工具栏「插入输入框并回到对话」（评论闭环）。 */
  onInsertCommentsAndReveal?: (() => void) | null;
  /** 会话的 Lead 任务（与停靠区共用一份）；null = 没接 Lead。 */
  lead: LeadTaskState | null;
  /** 当前会话归属的事项数据（进展页签用）；null = 普通对话，未关联事项。 */
  itemData?: SessionItemPanelData | null;
  /** 会话的子任务（与输入框上方的概况共用一份）；null = 没有。 */
  tasks?: SessionTasks | null;
};

export function useSessionPanelModel(model: SessionPanelModel): SessionPanelModel {
  const {
    sessionId, cwd, summary, repos, selectedRoot, onSelectRoot, onChanged, comments, onAddComment, onRemoveComment,
    touchedPaths, turnTouchedPaths, browserSuggestions, onMention, onInsertPrompt, onInsertCommentsAndReveal, lead, itemData, tasks,
  } = model;
  return useMemo(() => ({
    sessionId, cwd, summary, repos, selectedRoot, onSelectRoot, onChanged, comments, onAddComment, onRemoveComment,
    touchedPaths, turnTouchedPaths, browserSuggestions, onMention, onInsertPrompt, onInsertCommentsAndReveal, lead, itemData, tasks,
  }), [
    sessionId, cwd, summary, repos, selectedRoot, onSelectRoot, onChanged, comments, onAddComment, onRemoveComment,
    touchedPaths, turnTouchedPaths, browserSuggestions, onMention, onInsertPrompt, onInsertCommentsAndReveal, lead, itemData, tasks,
  ]);
}

/** 对话链接在面板加载前也要知道文件树能切换到哪些目录，不能依赖懒加载的页签组件。 */
export function useSessionFileRoots({ cwd, selectedRoot, repos }: Pick<SessionPanelModel, "cwd" | "selectedRoot" | "repos">) {
  useWorkspaces();
  const dirs = workspaceOf(cwd)?.dirs;
  return useMemo(() => {
    const extra = (repos ?? []).map((repo) => ({ path: repo.root, name: repo.name, isCwdRepo: repo.isCwdRepo }));
    return workspaceFileRootModel(cwd, selectedRoot, dirs ?? [], extra);
  }, [cwd, selectedRoot, dirs, repos]);
}

/** 「更改」用的仓库清单：多仓库清单没到时按单仓库摘要显示；都没有为 null。 */
export function changeReposOf(model: Pick<SessionPanelModel, "cwd" | "summary" | "repos">): readonly RepoChangesDto[] | null {
  if (model.repos && model.repos.length > 0) return model.repos;
  return model.summary?.isRepo ? singleRepo(model.cwd, model.summary) : null;
}

/** 有没有「更改」可看：会话目录是仓库，或清单里有别的仓库（会话开在父目录）。 */
export function hasChanges(model: Pick<SessionPanelModel, "summary" | "repos">): boolean {
  return !!model.summary?.isRepo || (model.repos?.length ?? 0) > 0;
}
