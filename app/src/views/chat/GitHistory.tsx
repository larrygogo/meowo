import { useEffect, useRef, useState } from "react";
import { gitBlame, gitHistory, gitHistoryDiff, gitHistoryFiles } from "../../api";
import type { GitHistoryEntryDto } from "../../generated/contracts/GitHistoryEntryDto";
import type { GitBlameLineDto } from "../../generated/contracts/GitBlameLineDto";
import type { GitChangedFileDto } from "../../generated/contracts/GitChangedFileDto";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { Icon } from "../../icons/Icon";
import { icRefresh } from "../../icons/glyphs";
import { icArrowLeft } from "../../icons/glyphs.scm";
import { LineCounts } from "./diffShared";
import { LazyChangesView } from "./lazyDiff";
import "./workspaceTools.css";

export function GitToolHeader({ title, onBack, refresh }: { title: string; onBack: () => void; refresh: () => void }) {
  const t = useT();
  return (
    <div className="chat-diff-filehead">
      <button type="button" className="chat-diff-iconbtn" aria-label={t.chat.diffBack} data-tip={t.chat.diffBack} onClick={onBack}>
        <Icon glyph={icArrowLeft} size={14} />
      </button>
      <span className="chat-diff-path" data-tip={title}>{title}</span>
      <button type="button" className="chat-diff-iconbtn" aria-label={t.chat.gitRefresh} data-tip={t.chat.gitRefresh} onClick={refresh}>
        <Icon glyph={icRefresh} size={14} />
      </button>
    </div>
  );
}

// 大提交或分支很多的仓库分批渲染，搜索仍覆盖完整清单。
export function useGitList<T>(items: readonly T[] | null, name: (item: T) => string, label: string) {
  const t = useT();
  const [search, setSearch] = useState("");
  const [limit, setLimit] = useState(120);
  const needle = search.trim().toLowerCase();
  const matches = needle ? items?.filter((item) => name(item).toLowerCase().includes(needle)) : items;
  const searchBox = items && (items.length > 12 || search) ? (
    <input type="search" className="chat-diff-search" value={search} aria-label={label} placeholder={label}
      onChange={(e) => { setSearch(e.target.value); setLimit(120); }} />
  ) : null;
  const footer = matches && matches.length > limit
    ? <button type="button" className="scm-repo" onClick={() => setLimit((count) => count + 120)}>{t.chat.gitLoadMore}</button>
    : needle && matches?.length === 0 ? <div className="scm-empty">{t.chat.searchNoMatch}</div> : null;
  return { rows: matches?.slice(0, limit), searchBox, footer };
}

function CommitFiles({ cwd, oid, onBack }: { cwd: string; oid: string; onBack: () => void }) {
  const t = useT();
  const [files, setFiles] = useState<GitChangedFileDto[] | null>(null);
  const [error, setError] = useState("");
  const [path, setPath] = useState<string | null>(null);
  const [revision, setRevision] = useState(0);
  const list = useGitList(files, (file) => file.path, t.chat.diffSearchPlaceholder);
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
  if (path && files) {
    return <LazyChangesView cwd={cwd} initialPath={path} onBack={() => setPath(null)} readOnly
      summary={{ gitAvailable: true, isRepo: true, branch: null, ahead: null, behind: null, files }}
      comments={[]} touchedPaths={[]} turnTouchedPaths={[]} onAddComment={() => {}} onRemoveComment={() => {}}
      escOverrideRef={escape} fetchDiff={(rel) => gitHistoryDiff(cwd, oid, rel)} />;
  }
  return (
    <div className="workspace-panel">
      <GitToolHeader title={oid} onBack={onBack} refresh={() => setRevision((r) => r + 1)} />
      {list.searchBox}
      <div className="workspace-list">
        {error ? <div role="alert" className="scm-empty is-error">{error}</div> : !files?.length &&
          <div className="scm-empty">{files ? t.chat.gitNoFiles : t.chat.gitLoading}</div>}
        {list.rows?.map((file) => (
          <button key={file.path} type="button" className="scm-repo workspace-file" onClick={() => setPath(file.path)}>
            <span>{file.status}</span><span className="workspace-path">{file.path}</span><LineCounts file={file} />
          </button>
        ))}
        {list.footer}
      </div>
    </div>
  );
}

const COMMITS = 40;
const LINES = 200;
type Page = { revision?: string; commits: GitHistoryEntryDto[]; lines: GitBlameLineDto[]; more: boolean };

function HistoryList({ cwd, path, blame, open }: {
  cwd: string; path: string | null; blame: boolean; open: (oid: string) => void;
}) {
  const t = useT();
  const [page, setPage] = useState<Page>({ commits: [], lines: [], more: false });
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
  return (
    <div className="workspace-list">
      {blame && <div className="scm-empty">{t.chat.gitBlameHint}</div>}
      {page.commits.map((commit) => (
        <button type="button" key={commit.oid} className="scm-repo workspace-commit" onClick={() => open(commit.oid)}>
          <span>{commit.subject || commit.oid.slice(0, 8)}</span>
          <span>{commit.author} · {commit.date.slice(0, 10)} · {commit.oid.slice(0, 8)}</span>
        </button>
      ))}
      {page.lines.length > 0 && <div className="workspace-lines">
        {page.lines.map((line, i) => (
          <button key={i} type="button" className="scm-repo workspace-line" onClick={() => open(line.oid)}>
            <span>{i + 1}</span><span>{line.oid.slice(0, 8)}</span><span data-tip={line.author}>{line.author}</span><code>{line.text}</code>
          </button>
        ))}
      </div>}
      {error && <div role="alert" className="scm-empty is-error">{error}</div>}
      {loading ? <div className="scm-empty">{t.chat.gitLoading}</div> : page.more ? (
        <button type="button" className="scm-repo" onClick={() => setQuery({
          offset: blame ? page.lines.length : page.commits.length, anchor: page.revision ?? page.commits[0]?.oid ?? null,
        })}>{t.chat.gitLoadMore}</button>
      ) : !error && !page.commits.length && !page.lines.length &&
        <div className="scm-empty">{blame ? t.chat.gitNoLines : t.chat.gitNoHistory}</div>}
    </div>
  );
}

export function GitHistory({ cwd, path = null, initialBlame = false, onClose }: {
  cwd: string; path?: string | null; initialBlame?: boolean; onClose: () => void;
}) {
  const t = useT();
  const [blame, setBlame] = useState(initialBlame);
  const [revision, setRevision] = useState(0);
  const [oid, setOid] = useState<string | null>(null);
  return (
    <>
      <div className="workspace-panel" hidden={!!oid}>
        <GitToolHeader title={path ?? t.chat.gitHistory} onBack={onClose} refresh={() => setRevision((r) => r + 1)} />
        {path && <div className="chat-diff-tabs workspace-tabs">
          <button type="button" className={blame ? "" : "is-active"} aria-pressed={!blame} onClick={() => setBlame(false)}>{t.chat.gitFileHistory}</button>
          <button type="button" className={blame ? "is-active" : ""} aria-pressed={blame} onClick={() => setBlame(true)}>{t.chat.gitBlame}</button>
        </div>}
        <HistoryList key={String(blame) + revision} cwd={cwd} path={path} blame={blame} open={setOid} />
      </div>
      {oid && <CommitFiles cwd={cwd} oid={oid} onBack={() => setOid(null)} />}
    </>
  );
}
