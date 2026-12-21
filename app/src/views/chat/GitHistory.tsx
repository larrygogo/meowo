import { Fragment, useEffect, useLayoutEffect, useRef, useState } from "react";
import { gitBlame, gitHistory, gitHistoryDiff, gitHistoryFiles } from "../../api";
import type { GitHistoryEntryDto } from "../../generated/contracts/GitHistoryEntryDto";
import type { GitBlameLineDto } from "../../generated/contracts/GitBlameLineDto";
import type { GitChangedFileDto } from "../../generated/contracts/GitChangedFileDto";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { restoreFocus } from "../../focusRestore";
import { folderName } from "../../paths";
import { Icon } from "../../icons/Icon";
import { icChevronRight, icClock, icGitBranch } from "../../icons/glyphs.chat";
import { FileIcon, LineCounts } from "./diffShared";
import { LazyChangesView } from "./lazyDiff";
import { moveAmongRows } from "./listKeys";
import { CommitId, GitMore, GitSearch, GitToolHeader } from "./GitToolPanel";

type Commit = Pick<GitHistoryEntryDto, "oid" | "author"> & Partial<Pick<GitHistoryEntryDto, "subject" | "date">>;

// 打开详情时保留上一层列表，返回时把键盘焦点交还给原来的行。
function useGitSelection<T>() {
  const [selected, setSelected] = useState<T | null>(null);
  const origin = useRef<HTMLElement | null>(null);
  useLayoutEffect(() => {
    if (selected === null && origin.current) {
      restoreFocus(origin.current);
      origin.current = null;
    }
  }, [selected]);
  const open = (item: T) => {
    origin.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    setSelected(item);
  };
  return [selected, open, () => setSelected(null)] as const;
}

function CommitFiles({ cwd, commit, onBack }: { cwd: string; commit: Commit; onBack: () => void }) {
  const t = useT();
  const { oid, subject, author, date } = commit;
  const [files, setFiles] = useState<GitChangedFileDto[] | null>(null);
  const [error, setError] = useState("");
  const [path, openFile, closeFile] = useGitSelection<string>();
  const [revision, setRevision] = useState(0);
  const [search, setSearch] = useState("");
  const [limit, setLimit] = useState(120);
  const escape = useRef<(() => void) | null>(null);
  useEffect(() => {
    let current = true;
    setError("");
    gitHistoryFiles(cwd, oid).then(
      (items) => { if (current) setFiles(items); },
      (e) => { if (current) setError(formatBackendError(e, t.locale)); },
    );
    return () => { current = false; };
  }, [cwd, oid, revision, t.locale]);
  const needle = search.trim().toLowerCase();
  const matches = needle ? files?.filter((file) => file.path.toLowerCase().includes(needle)) : files;
  const totals = matches?.reduce((sum, file) => ({
    additions: sum.additions + (file.additions ?? 0), deletions: sum.deletions + (file.deletions ?? 0),
  }), { additions: 0, deletions: 0 });
  // 浏览差异时保留清单的位置、搜索词和加载进度，返回后可继续审阅相邻文件。
  return <>
    <div className="git-panel" hidden={!!path}>
      <GitToolHeader title={t.chat.gitCommitTitle} context={folderName(cwd)} onBack={onBack} refresh={() => setRevision((r) => r + 1)} />
      <div className="git-tool-list" onKeyDown={(e) => moveAmongRows(e, ".git-file-row")}>
        <div className="git-commit-summary">
          {subject && <h3>{subject}</h3>}
          <div className="git-commit-meta">
            <span data-tip={author}>{author}</span>
            {date && <time dateTime={date} data-tip={date}>{date.slice(0, 10)} {date.slice(11, 16)}</time>}
            <CommitId oid={oid} />
          </div>
        </div>
        {!!files && (files.length > 12 || search) && <GitSearch label={t.chat.diffSearchPlaceholder} value={search}
          onChange={(value) => { setSearch(value); setLimit(120); }} />}
        {error ? <div role="alert" className="scm-empty is-error">{error}</div> : !files?.length &&
          <div className="scm-empty">{files ? t.chat.gitNoFiles : t.chat.gitLoading}</div>}
        {!!files?.length && <div className="git-files-count">
          {t.chat.gitFilesChanged}<span className="scm-count">{matches?.length}</span><LineCounts file={totals} />
        </div>}
        {matches?.slice(0, limit).map((file) => (
          <button key={file.path} type="button" className="git-file-row" onClick={() => openFile(file.path)} data-tip={file.path}>
            <FileIcon /><span className="git-file-name">{file.path}</span><LineCounts file={file} />
            <span className={"scm-status is-" + file.status.toLowerCase()} aria-label={t.chat.diffStatusName[file.status]}>{file.status}</span>
          </button>
        ))}
        {needle && !matches?.length && <div className="scm-empty is-clean">{t.chat.searchNoMatch}</div>}
        {matches && matches.length > limit && <GitMore onClick={() => setLimit((n) => n + 120)} />}
      </div>
    </div>
    {path && files && <LazyChangesView cwd={cwd} initialPath={path} onBack={closeFile} readOnly
      summary={{ gitAvailable: true, isRepo: true, branch: null, ahead: null, behind: null, files }}
      comments={[]} touchedPaths={[]} turnTouchedPaths={[]} onAddComment={() => {}} onRemoveComment={() => {}}
      escOverrideRef={escape} fetchDiff={(rel) => gitHistoryDiff(cwd, oid, rel)} />}
  </>;
}

function BlameLines({ lines, open }: { lines: GitBlameLineDto[]; open: (commit: Commit) => void }) {
  const t = useT();
  const groups = [];
  for (let start = 0; start < lines.length;) {
    const line = lines[start];
    let end = start + 1;
    while (end < lines.length && lines[end].oid === line.oid) end++;
    const first = start;
    groups.push(
      <button key={first} type="button" className="git-blame-block" onClick={() => open(line)}
        aria-label={[line.author, line.oid.slice(0, 8), t.chat.gitBlameLines, (first + 1) + "–" + end].join(" ")}>
        <span className="git-blame-source">
          <span data-tip={line.author}>{line.author}</span><code>{line.oid.slice(0, 8)}</code><Icon glyph={icChevronRight} size={12} />
        </span>
        {lines.slice(first, end).map((row, i) => (
          <span className="git-blame-line" key={first + i}>
            <span>{first + i + 1}</span><code>{row.text || " "}</code>
          </span>
        ))}
      </button>,
    );
    start = end;
  }
  return groups;
}

const COMMITS = 40;
const LINES = 200;
type Page = { revision?: string; commits: GitHistoryEntryDto[]; lines: GitBlameLineDto[]; more: boolean };

function HistoryList({ cwd, path, blame, open, branch }: {
  cwd: string; path: string | null; blame: boolean; open: (commit: Commit) => void; branch: string | null;
}) {
  const t = useT();
  const [page, setPage] = useState<Page>({ commits: [], lines: [], more: false });
  const [search, setSearch] = useState("");
  const [query, setQuery] = useState<{ offset: number; anchor: string | null }>({ offset: 0, anchor: null });
  const [error, setError] = useState("");
  const [loading, setLoading] = useState(true);
  useEffect(() => {
    let current = true;
    const { anchor, offset } = query;
    setLoading(true);
    setError("");
    const load = async () => {
      if (blame && path) {
        const { revision, lines: rows } = await gitBlame(cwd, path, anchor, offset);
        if (current) setPage((prev) => ({ ...prev, revision, lines: [...prev.lines.slice(0, offset), ...rows.slice(0, LINES)], more: rows.length > LINES }));
      } else {
        const rows = await gitHistory(cwd, path, anchor, offset);
        if (current) setPage((prev) => ({ ...prev, commits: [...prev.commits.slice(0, offset), ...rows.slice(0, COMMITS)], more: rows.length > COMMITS }));
      }
    };
    load().catch((e) => { if (current) setError(formatBackendError(e, t.locale)); })
      .finally(() => { if (current) setLoading(false); });
    return () => { current = false; };
  }, [blame, cwd, path, query, t.locale]);
  // 维持 Git 的提交顺序。日期沿用作者时区，避免与同一行显示的时间错开。
  const needle = search.trim().toLowerCase();
  const commits = needle ? page.commits.filter((item) =>
    [item.subject, item.author, item.oid].some((field) => field.toLowerCase().includes(needle))) : page.commits;
  return <>
    {!blame && !!page.commits.length &&
      <GitSearch label={t.chat.gitCommitFilter} placeholder={t.chat.gitCommitPlaceholder} value={search} onChange={setSearch} />}
    <div className="git-tool-list" aria-busy={loading} onKeyDown={(e) => moveAmongRows(e, ".git-commit-row, .git-blame-block")}>
      {blame && page.revision && <div className="git-blame-revision">
        <span>{t.chat.gitBlameRevision}</span><CommitId oid={page.revision} />
        <span className="git-blame-hint">{t.chat.gitBlameHint}</span>
      </div>}
      {commits.map((commit, i) => {
        const date = commit.date.slice(0, 10);
        const dateStart = date !== commits[i - 1]?.date.slice(0, 10);
        const dateEnd = date !== commits[i + 1]?.date.slice(0, 10);
        return <Fragment key={commit.oid}>
          {dateStart && <div className="git-day">
            <Icon glyph={icClock} size={12} /><time dateTime={date}>{date}</time>
            {!i && branch && <span data-tip={branch}><Icon glyph={icGitBranch} size={12} /><span>{branch}</span></span>}
          </div>}
          <button type="button" className="git-commit-row" onClick={() => open(commit)}>
            <span aria-hidden className={"git-timeline" + (dateStart ? " is-first" : "") + (dateEnd ? " is-last" : "")} />
            <span className="git-commit-info">
              <span data-tip={commit.subject}>{commit.subject || commit.oid.slice(0, 8)}</span>
              <span className="git-commit-meta">
                <span data-tip={commit.author}>{commit.author}</span><code>{commit.oid.slice(0, 8)}</code>
              </span>
            </span>
            <time dateTime={commit.date} data-tip={commit.date}>{commit.date.slice(11, 16)}</time>
            <Icon glyph={icChevronRight} size={12} />
          </button>
        </Fragment>;
      })}
      {needle && commits.length === 0 && <div className="scm-empty is-clean">{t.chat.gitHistoryEmpty}</div>}
      {!!page.lines.length && <BlameLines lines={page.lines} open={open} />}
      {error && <div role="alert" className="scm-empty is-error">{error}</div>}
      {loading ? <div role="status" className="scm-empty">{t.chat.gitLoading}</div> : page.more ? (
        <GitMore onClick={() => setQuery({
          offset: blame ? page.lines.length : page.commits.length, anchor: page.revision ?? page.commits[0]?.oid ?? null,
        })} />
      ) : !error && !page.commits.length && !page.lines.length &&
        <div className="scm-empty is-clean">{blame ? t.chat.gitNoLines : t.chat.gitNoHistory}</div>}
    </div>
  </>;
}

export function GitHistory({ cwd, path = null, initialBlame = false, branch = null, onClose }: {
  cwd: string; path?: string | null; initialBlame?: boolean; branch?: string | null; onClose: () => void;
}) {
  const t = useT();
  const [blame, setBlame] = useState(initialBlame);
  const [revision, setRevision] = useState(0);
  const [commit, openCommit, closeCommit] = useGitSelection<Commit>();
  const directory = path?.includes("/") ? path.slice(0, path.lastIndexOf("/")) : folderName(cwd);
  return (
    <>
      <div className="git-panel" hidden={!!commit}>
        <GitToolHeader title={path ? folderName(path) : t.chat.gitHistoryTitle} context={directory}
          onBack={onClose} refresh={() => setRevision((r) => r + 1)} />
        {path && <div className="chat-diff-tabs git-file-tabs">
          <button type="button" className={blame ? "" : "is-active"} aria-pressed={!blame} onClick={() => setBlame(false)}>{t.chat.gitFileHistory}</button>
          <button type="button" className={blame ? "is-active" : ""} aria-pressed={blame} onClick={() => setBlame(true)}>{t.chat.gitBlame}</button>
        </div>}
        <HistoryList key={String(blame) + revision} branch={branch} cwd={cwd} path={path} blame={blame} open={openCommit} />
      </div>
      {commit && <CommitFiles cwd={cwd} commit={commit} onBack={closeCommit} />}
    </>
  );
}
