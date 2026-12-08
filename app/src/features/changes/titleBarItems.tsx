/// 标题栏贡献：Git 的两项——分支 + 改动胶囊（手机上非仓库时换成「文件」钮），和 PR。
/// PR 的查询（usePullRequest）跟着 PR 贡献项走。由 ChatWindow 汇总进 ChatTitleBar 的 items（D10：标题栏不认识贡献者）。
/// JSX 逐字搬自 ChatTitleBar，类名、DOM 结构、条件、文案不变。
import { useEffect, useState } from "react";
import { getPullRequest, getPullRequestByUrl, openLink, type GitDiffSummaryDto, type PullRequestDto } from "../../api";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icFolder } from "../../icons/glyphs";
import { icGitBranch, icPullRequest } from "../../icons/glyphs.chat";
import { remoteUi } from "../../remoteMode";
import { forgeKind, forgeText, kindOfUrl } from "../../views/chat/forgeWords";
import { GitStatusChip, PullRequestChip } from "../../views/chat/TitleBarTools";
import { titleCollapse } from "../titleBar/titleOverflow";
import type { ToolbarItem } from "../toolbarSlot/types";

const PR_ICON = (
  <Icon glyph={icPullRequest} size={14} />
);
const GIT_ICON = (
  <Icon glyph={icGitBranch} size={14} />
);

/// 标题栏的 PR（对照 Kimi 标题栏）：会话里 agent 用 gh 建过、动过 PR 时看最近的那个（按链接查，
/// 见 sessionPrs：agent 常在临时 worktree 里另切分支建 PR，按目录分支只能查到旧的）；一个都没有、
/// 或按链接查不到时，看当前分支的 PR。换目录 / 换分支 / 换 PR 时查一次，之后 3 分钟一次——查 PR 要联网，
/// 不跟改动摘要的轮询走（后端另按目录、按链接各缓存 60s）。手机不查：桌面专用命令，桥上不放行。
export function usePullRequest(cwd: string | null, branch: string | null, sessionPrUrl: string | null): PullRequestDto | null {
  const [pullRequest, setPullRequest] = useState<PullRequestDto | null>(null);
  useEffect(() => {
    setPullRequest(null);
    if (!cwd || (!branch && !sessionPrUrl) || remoteUi()) return;
    let alive = true;
    const byBranch = () => (branch ? getPullRequest(cwd) : Promise.resolve(null));
    const lookup = () => (sessionPrUrl ? getPullRequestByUrl(cwd, sessionPrUrl).then((pr) => pr ?? byBranch()) : byBranch());
    const fetchPr = () => void lookup().then((pr) => { if (alive) setPullRequest(pr ?? null); }).catch(() => {});
    fetchPr();
    // 窗口隐藏时不查（规格：PR/CI 轮询隐藏时 0 次），首次查询照常。
    const timer = window.setInterval(() => { if (document.visibilityState !== "hidden") fetchPr(); }, 180_000);
    return () => { alive = false; window.clearInterval(timer); };
  }, [cwd, branch, sessionPrUrl]);
  return pullRequest;
}

export function useGitTitleItems({ cwd, prCwd, gitSummary, changesOpen, panelOpen, onToggleChanges, sessionPrUrl = null, onPullRequest }: {
  cwd: string | null;
  /** 查 PR 的目录：工作目录不是仓库时是第一个仓库（与标题栏分支同一个），见 ChatWindow。 */
  prCwd?: string | null;
  gitSummary: GitDiffSummaryDto | null;
  /** 停靠面板开着且在改动页签。 */
  changesOpen: boolean;
  panelOpen: boolean;
  onToggleChanges: () => void;
  /** 会话里 agent 最近建过、动过的 PR 链接（见 sessionPrs）。有它就先看它，不看目录分支。 */
  sessionPrUrl?: string | null;
  /** 查到的 PR 报给对话窗：Ctrl+K 的「打开 PR」用同一份，不再多查一次（UI 优化 #53）。 */
  onPullRequest?: (pr: PullRequestDto | null) => void;
}): ToolbarItem[] {
  const t = useT();
  const pullRequest = usePullRequest(prCwd ?? cwd, gitSummary?.isRepo ? gitSummary.branch : null, sessionPrUrl);
  useEffect(() => { onPullRequest?.(pullRequest); }, [pullRequest, onPullRequest]);
  const showGit = !!cwd && !!gitSummary?.isRepo;
  const showFiles = remoteUi() && !!cwd && !!gitSummary && !gitSummary.isRepo;
  return [
    {
      // 分支 + 改动：点开 / 收起改动页签（远程放行改动列表，remote.rs 模块头「例外」）。
      // 手机上非仓库时同一位置是「文件」钮。手机上不收（collapse=null）：它是 push/PR/合并的唯一入口，
      // 收起后只剩图标加改动数，约 40px，放得下（调研 m1：393 宽及以下原先整项被收掉，进不去「更改」）。
      id: "git",
      group: "3_git",
      order: 10,
      when: showGit || showFiles,
      collapse: remoteUi() ? null : titleCollapse("git"),
      // 纯信息档：领先 / 落后数与 PR 状态字同一档，分支名一档。
      compact: [
        { step: "prState", selector: ".tb-pr-state, .tb-git-pill.is-ahead, .tb-git-pill.is-behind" },
        { step: "branch", selector: ".tb-git-branch" },
      ],
      render: () => (showGit && gitSummary
        ? <GitStatusChip key="git" summary={gitSummary} active={changesOpen} onToggle={onToggleChanges} />
        : (
          <button key="files" type="button" className={"chat-todo-btn" + (panelOpen ? " is-active" : "")} aria-label={t.chat.filesTab} data-tip={t.chat.filesTab} aria-pressed={panelOpen} onClick={onToggleChanges}>
            <Icon glyph={icFolder} size={16} />
          </button>
        )),
      menu: () => [{ key: "git", label: showGit ? t.chat.diff : t.chat.filesTab, icon: showGit ? GIT_ICON : <Icon glyph={icFolder} size={14} />, onClick: onToggleChanges, checked: showGit ? changesOpen : panelOpen }],
    },
    {
      id: "pr",
      group: "3_git",
      order: 20,
      when: !!pullRequest,
      collapse: titleCollapse("pr"),
      compact: [{ step: "prState", selector: ".tb-pr-state, .tb-git-pill.is-ahead, .tb-git-pill.is-behind" }],
      render: () => pullRequest && <PullRequestChip pr={pullRequest} />,
      menu: () => {
        if (!pullRequest) return [];
        const url = pullRequest.url;
        const ft = forgeText(t, pullRequest.forge ? forgeKind(pullRequest.forge) : kindOfUrl(url));
        return [{ key: "pr", label: ft.prOpenTip(pullRequest.number, ""), icon: PR_ICON, onClick: () => void openLink(url).catch(() => {}) }];
      },
    },
  ];
}
