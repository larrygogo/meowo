import { useCallback, useEffect, useRef, useState } from "react";
import { getGitChangesOverview, getGitDiffSummary, type GitDiffSummaryDto, type RepoChangesDto } from "../../api";

export type SessionChanges = {
  /** 会话目录自己的 git 摘要；null = 还没拉到或目录不可读。 */
  summary: GitDiffSummaryDto | null;
  /** 各入口与标题栏用的摘要：工作目录是仓库就是它自己；不是的话取选中的仓库（没选过就第一个）。 */
  effectiveSummary: GitDiffSummaryDto | null;
  /** 多仓库「更改」清单；null = 还没拉到。 */
  repos: RepoChangesDto[] | null;
  /** 「更改」「文件」共用的选中仓库 / 目录。 */
  selectedRoot: string | null;
  selectRoot: (root: string) => void;
  /** git 写操作之后立刻重拉摘要和清单，不等 5 秒轮询。 */
  refresh: () => void;
  /** 标题栏查 PR 的目录：工作目录是仓库就用它，否则用第一个仓库。 */
  prCwd: string | null;
};

type CacheEntry = { repos: RepoChangesDto[] | null; selectedRoot: string | null; usedRoots: Set<string> };

const sameJson = <T,>(prev: T, next: T): T => (JSON.stringify(prev) === JSON.stringify(next) ? prev : next);

/**
 * 会话「更改」的数据层：git 摘要、多仓库清单、选中仓库、按会话缓存、在途去重与轮询。
 * 桌面侧栏、手机面板、标题栏胶囊、欢迎面板、命令面板都读这一份，不各自拉。
 *
 * @param panelVisible 面板可见：每次转为可见都重拉一次（agent 随时在提交 / 改文件）。
 * @param diffTabShown 「更改」页签正显示：每 5 秒重拉（照 Kimi Code 的改动面板）。
 */
export function useSessionChanges({ sessionId, cwd, touchedKey, commandsKey, panelVisible, diffTabShown }: {
  sessionId: number;
  /** 会话目录；目录已删时传 null，什么都不拉。 */
  cwd: string | null;
  touchedKey: string;
  commandsKey: string;
  panelVisible: boolean;
  diffTabShown: boolean;
}): SessionChanges {
  // 换会话不能露出上一个会话的仓库分组（同一个工作目录的两个会话改的仓库不同）。但一律清空会让「更改」页
  // 每次切会话都先空一下再画回来（2026-11-18 用户：「每次切换会话，更改页都会闪烁一次」）。按会话记住上一次
  // 的清单：切回来先显示它自己的旧结果，后台照常刷新、内容没变不重画；没来过的会话才从空开始。
  // 状态带上归属键（cacheKey = sessionId + cwd），切会话首帧即按新会话取缓存或置空，不留上一会话的尾巴。
  const cacheKey = `${sessionId}\u0000${cwd ?? ""}`;
  const cacheKeyRef = useRef(cacheKey);
  cacheKeyRef.current = cacheKey;
  const cwdRef = useRef(cwd);
  cwdRef.current = cwd;
  const mountedRef = useRef(true);
  useEffect(() => {
    mountedRef.current = true;
    return () => { mountedRef.current = false; };
  }, []);

  const summaryCacheRef = useRef(new Map<string, GitDiffSummaryDto>());
  const [summaryState, setSummaryState] = useState<{ cwd: string | null; data: GitDiffSummaryDto | null }>(() => ({
    cwd,
    data: null,
  }));
  const summary = summaryState.cwd === cwd
    ? summaryState.data
    : (cwd ? summaryCacheRef.current.get(cwd) ?? null : null);

  // 多仓库「更改」（用户要求 2026-11-09）：会话改过的文件可能在别的仓库 / 新开的 worktree 里，
  // 工作目录也可能是父目录。面板可见时拉一次、「更改」开着时随 5 秒轮询一起刷新；内容没变不换对象。
  const cacheRef = useRef(new Map<string, CacheEntry>());
  const [state, setState] = useState<{ key: string; repos: RepoChangesDto[] | null; selectedRoot: string | null }>(() => ({
    key: cacheKey,
    repos: null,
    selectedRoot: null,
  }));
  const current = state.key === cacheKey
    ? state
    : (() => {
        const cached = cacheRef.current.get(cacheKey);
        return { key: cacheKey, repos: cached?.repos ?? null, selectedRoot: cached?.selectedRoot ?? null };
      })();
  const { repos, selectedRoot } = current;
  const selectedRootRef = useRef(selectedRoot);
  selectedRootRef.current = selectedRoot;
  // 认出过的仓库 / worktree 粘住：命令和编辑记录会随翻页滑出加载窗口，滑出去就又认不出来，
  // 列表里的 worktree 忽隐忽现。按会话记着，下次拉清单时当作「碰过的路径」一并交给后端。
  const usedRootsRef = useRef<{ key: string; roots: Set<string> }>({ key: cacheKey, roots: new Set() });

  useEffect(() => {
    // 只记「属于当前会话」的状态：换会话那一帧状态还是上一个会话的，不能记到新会话名下。
    if (state.key !== cacheKey) return;
    const cache = cacheRef.current;
    cache.delete(cacheKey);
    const usedRoots = usedRootsRef.current.key === cacheKey ? new Set(usedRootsRef.current.roots) : new Set<string>();
    cache.set(cacheKey, { repos: state.repos, selectedRoot: state.selectedRoot, usedRoots });
    // 只留最近 20 个会话，长时间不关窗口也不涨内存。
    while (cache.size > 20) cache.delete(cache.keys().next().value as string);
  }, [cacheKey, state]);
  useEffect(() => {
    const cached = cacheRef.current.get(cacheKey);
    usedRootsRef.current = { key: cacheKey, roots: cached ? new Set(cached.usedRoots) : new Set() };
    setState({ key: cacheKey, repos: cached?.repos ?? null, selectedRoot: cached?.selectedRoot ?? null });
  }, [cacheKey]);

  const selectRoot = useCallback((next: string) => {
    const key = cacheKeyRef.current;
    selectedRootRef.current = next;
    setState((prev) => {
      const baseRepos = prev.key === key ? prev.repos : (cacheRef.current.get(key)?.repos ?? null);
      return { key, repos: baseRepos, selectedRoot: next };
    });
  }, []);

  // 上一轮还没回来就不发下一轮：仓库多时一轮可能超过 5 秒，不拦会越积越多（做空复现）。
  // 在途时又要拉（会话又改了文件、面板刚打开）：记一笔，这一轮回来后用最新参数补拉一次。只挡不记
  // 的话，被取消的那轮结果作废、新的又被挡掉，就再也不拉了（做空复现：入口因此又消失）。
  const inflightRef = useRef(false);
  const againRef = useRef(false);
  const loadReposRef = useRef<() => void>(() => {});
  const loadRepos = useCallback(() => {
    if (!cwd) return;
    if (inflightRef.current) { againRef.current = true; return; }
    inflightRef.current = true;
    const forKey = cacheKey;
    const used = usedRootsRef.current.key === forKey
      ? usedRootsRef.current.roots
      : cacheRef.current.get(forKey)?.usedRoots;
    // 粘住的仓库排最前：后端最多查 MAX_ROOT_LOOKUPS 个不同目录，排在编辑过的文件后面会被截掉（做空）。
    const touched = [...(used ?? []), ...(touchedKey ? touchedKey.split("\0") : [])];
    getGitChangesOverview(cwd, touched, commandsKey ? commandsKey.split("\u0001") : [], selectedRootRef.current ?? "")
      .then((result) => {
        // 必须精确核对 (sessionId, cwd)：此前只比 cwd 且被 `!cancelled()` 放行，切会话时
        // 旧会话晚到的结果会覆盖新会话清单，或把旧会话的仓库永久粘进新会话（2026-12-14 客户反馈）。
        if (forKey !== cacheKeyRef.current) return;
        if (usedRootsRef.current.key !== forKey) usedRootsRef.current = { key: forKey, roots: new Set() };
        for (const repo of result) if (!repo.isCwdRepo) usedRootsRef.current.roots.add(repo.root);
        setState((prev) => {
          const baseRepos = prev.key === forKey ? prev.repos : (cacheRef.current.get(forKey)?.repos ?? null);
          const baseSelected = prev.key === forKey ? prev.selectedRoot : (cacheRef.current.get(forKey)?.selectedRoot ?? null);
          const nextRepos = sameJson(baseRepos, result);
          if (prev.key === forKey && nextRepos === prev.repos) return prev;
          return { key: forKey, repos: nextRepos, selectedRoot: baseSelected };
        });
      })
      .catch(() => {})
      .finally(() => {
        inflightRef.current = false;
        if (againRef.current && mountedRef.current) {
          againRef.current = false;
          loadReposRef.current();
        }
      });
  }, [cacheKey, cwd, touchedKey, commandsKey]);
  loadReposRef.current = loadRepos;

  // 换了选中的仓库：它多半还只有分支和文件清单（没选中的仓库后端不算行数和已提交段），立刻补拉完整的。
  useEffect(() => {
    if (selectedRoot == null) return;
    loadReposRef.current();
  }, [selectedRoot]);

  const refresh = useCallback(() => {
    if (!cwd) return;
    const forCwd = cwd;
    getGitDiffSummary(forCwd)
      .then((result) => {
        if (forCwd === cwdRef.current) {
          setSummaryState((prev) => ({ cwd: forCwd, data: prev.cwd === forCwd ? sameJson(prev.data, result) : result }));
        }
      })
      .catch(() => {});
    loadReposRef.current();
  }, [cwd]);

  // 工作目录不是仓库（会话开在 workspace 这种父目录）时，面板没开也先拉一次：标题栏胶囊、Ctrl+Shift+G、
  // 面板「+」菜单这些入口都靠它才知道有没有改动可看（做空复现：此前全只认工作目录本身是不是仓库，
  // 这种会话根本打不开「更改」）。会话又改了文件（touched 变了）隔 2 秒再拉。
  const cwdNotRepo = !!summary && !summary.isRepo;
  useEffect(() => {
    if (!cwdNotRepo) return;
    const timer = window.setTimeout(() => loadRepos(), 2000);
    loadRepos();
    return () => { window.clearTimeout(timer); };
  }, [cwdNotRepo, loadRepos]);

  // 摘要只跟工作目录有关：按目录记住上一次的，换会话时先显示该目录自己的旧摘要，不先露出上一个目录的。
  useEffect(() => {
    if (summary && cwd) summaryCacheRef.current.set(cwd, summary);
  }, [cwd, summary]);
  useEffect(() => {
    if (!cwd) { setSummaryState({ cwd: null, data: null }); return; }
    setSummaryState({ cwd, data: summaryCacheRef.current.get(cwd) ?? null });
    let cancelled = false;
    getGitDiffSummary(cwd)
      .then((result) => {
        if (!cancelled) {
          setSummaryState((prev) => ({ cwd, data: prev.cwd === cwd ? sameJson(prev.data, result) : result }));
        }
      })
      .catch(() => { if (!cancelled) setSummaryState({ cwd, data: null }); });
    return () => { cancelled = true; };
  }, [cwd]);
  // 面板每次转为可见都重拉摘要:agent 随时在提交/改文件,进窗时拉的那份清单会过期
  // ——点开「更改」看到的是已提交文件的空 diff(实拍反馈)。git status 毫秒级,不设节流。
  useEffect(() => {
    if (!cwd || !panelVisible) return;
    let cancelled = false;
    getGitDiffSummary(cwd)
      .then((result) => { if (!cancelled) setSummaryState({ cwd, data: result }); })
      .catch(() => {});
    loadRepos();
    return () => { cancelled = true; };
  }, [cwd, panelVisible, loadRepos]);
  // 「更改」页签开着时每 5 秒重拉一次摘要（照 Kimi Code 的改动面板：agent 一边改，列表一边动）。
  // 内容没变就不换对象，免得 ChangesView 每 5 秒作废一遍缓存。
  useEffect(() => {
    if (!cwd || !diffTabShown) return;
    let cancelled = false;
    const timer = window.setInterval(() => {
      if (document.hidden) return;
      getGitDiffSummary(cwd)
        .then((result) => {
          if (!cancelled) {
            setSummaryState((prev) => ({ cwd, data: prev.cwd === cwd ? sameJson(prev.data, result) : result }));
          }
        })
        .catch(() => {});
      loadRepos();
    }, 5000);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [cwd, diffTabShown, loadRepos]);

  // 不是仓库时取选中的那个（只有它带增删行数），没选过就是第一个。
  const picked = repos && !summary?.isRepo
    ? repos.find((repo) => selectedRoot != null && repo.root.replace(/\\/g, "/").toLowerCase() === selectedRoot.replace(/\\/g, "/").toLowerCase()) ?? repos[0]
    : undefined;
  const effectiveSummary = summary?.isRepo ? summary : (picked?.summary ?? summary);
  const prCwd = summary?.isRepo ? cwd : (repos?.[0]?.root ?? cwd);
  return { summary, effectiveSummary, repos, selectedRoot, selectRoot, refresh, prCwd };
}
