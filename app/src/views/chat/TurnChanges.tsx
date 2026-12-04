import { memo, useContext, useId, useMemo, useState } from "react";
import type { ChatItem } from "../../api";
import { useT } from "../../i18n";
import { ChatCwdContext, editOutcome, relativize, UnifiedDiff } from "./ToolActivity";
import { ToolPreview } from "./ToolPreview";
import { languageForPath } from "./highlight";
import { toolStepsOfChat, type ToolStep } from "./toolSteps";
import { Icon } from "../../icons/Icon";
import { icPencil } from "../../icons/glyphs";
import { icSidebarRight } from "../../icons/glyphs.chat";
import { RevealChangeContext } from "./panelReveal";
import { collectStepChecks, editAffectsCheck, filesModifiedByCall, isDocPath, normPath, type CheckKind, type TurnCheck } from "./turnChecks";
import { revealItem } from "./foldMemory";
import { RELEASE_FOLLOW_EVENT } from "./useStickToBottom";
import { ChatActionsContext } from "./chatActions";

/// 折叠时露出的行数（Kimi 实拍：3 行 + 「还有 N 个文件」）。
const PREVIEW_ROWS = 3;

type FileChange = { path: string; added: number; removed: number; details: {
  id: string;
  file: ReturnType<typeof editOutcome>["files"][number];
  content: string | null;
  replaceAll: boolean;
  confirmed: boolean;
}[] };

/// 按文件汇总一段回复里的 Edit/Write：同一文件多次编辑合并成一行、增删累加，顺序按首次出现。
/// 失败的调用没落盘，不计。
export function collectFileChanges(items: ChatItem[], cwd: string | null): FileChange[] {
  return collectStepFileChanges(toolStepsOfChat(items), cwd);
}

function collectStepFileChanges(steps: ToolStep[], cwd: string | null): FileChange[] {
  const byPath = new Map<string, FileChange>();
  for (const { call: item, result } of steps) {
    if (item.kind !== "edit" && item.kind !== "write") continue;
    // 失败、被打断的调用没落盘，不计。
    if (result?.is_error || result?.interrupted) continue;
    const outcome = editOutcome(item, result);
    for (const file of outcome.files) {
      const path = relativize(file.path, cwd).replace(/\\/g, "/");
      const key = path.toLowerCase();
      const entry = byPath.get(key) ?? { path, added: 0, removed: 0, details: [] };
      entry.added += file.delta?.added ?? 0;
      entry.removed += file.delta?.removed ?? 0;
      entry.details.push({ id: item.id, file, content: outcome.detail?.kind === "write" ? outcome.detail.content : null,
        replaceAll: outcome.detail?.kind === "edit" && outcome.detail.replace_all, confirmed: !!result });
      byPath.set(key, entry);
    }
  }
  return [...byPath.values()];
}

/// 回复末尾的「N 个文件已修改」卡片（对照 Kimi 的回合改动汇总）：目录弱化、文件名加粗，
/// 增删数靠右；超过 3 个文件时折叠，点「还有 N 个文件」展开。
export const TurnChanges = memo(function TurnChanges({ items }: { items: ChatItem[] }) {
  return <TurnChangesView steps={toolStepsOfChat(items)} replyId={items[0]?.id ?? null} />;
});

/// 改动汇总本体：只认这一段的工具调用（带回执）。终端会话经上面的 TurnChanges 从 ChatItem 换，
/// 对话会话的新时间线从日志条目直接拼（chatsession/turns/tails.tsx）。
export const TurnChangesView = memo(function TurnChangesView({ steps, replyId }: {
  steps: ToolStep[];
  /** 这段回复第一条的 id：检查行的展开记忆按它分。 */
  replyId: string | null;
}) {
  const t = useT();
  const cwd = useContext(ChatCwdContext);
  const reveal = useContext(RevealChangeContext);
  const [expanded, setExpanded] = useState(false);
  const [openFile, setOpenFile] = useState<string | null>(null);
  const detailId = useId();
  // 代码排前、文档和任务记录（.lead、README）排后：只露前三行时，真正改的代码不该被挤进「还有 N 个文件」。
  const changed = collectStepFileChanges(steps, cwd);
  const files = [...changed.filter((file) => !isDocPath(file.path)), ...changed.filter((file) => isDocPath(file.path))];
  // 只在命令或回执变了时重算：流式输出时每来一段字这张卡都会重渲染，命令多、输出长时一次要 5~20ms（实测 100~400 条）。
  const runSignature = steps.map(({ call, result }) => `${call.kind === "run" ? call.id : ""}|${result
    ? `${result.id}:${result.text.length}:${result.is_error ? 1 : 0}:${result.interrupted ? 1 : 0}:${result.exit_code ?? ""}` : ""}`).join(",");
  // eslint-disable-next-line react-hooks/exhaustive-deps -- runSignature 已覆盖 collectTurnChecks 用到的全部字段
  const checks = useMemo(() => collectStepChecks(steps), [runSignature]);
  // 没改文件、检查又全都没有确定结果（多半是用户打断了）：这张卡说不出什么，不出。
  if (files.length === 0 && !checks.some((check) => check.status !== "unknown")) return null;
  const codeFiles = files.filter((file) => !isDocPath(file.path));
  // 最后一次检查之后又改了哪些代码文件：上面的「通过」不含这些改动。
  // 每条检查各自看：它之后有没有又改了代码。从最早一条「过时」的检查算起，列出之后改过的代码文件。
  // lint 点名了文件的，只看改没改到那几个文件（editAffectsCheck）。
  // 用命令改的文件（sed -i 之类）也算：只对它之前跑的检查算，命令自己里头跑的检查不算（先改后查）。
  // 工具改的文件带上绝对路径，和这一轮检查跑过的目录比，看它是不是落在别的子项目里（editAffectsCheck）。
  // 命令改的文件路径相对命令当时的目录，换算不出绝对路径，不参与这一项。
  const runEdits = runEditsOf(steps);
  const roots = [...new Set(checks.flatMap((check) => (check.dir ? [check.dir] : [])))];
  const staleEdits = new Map(checks.map((check) => {
    const tools = editedAfterIndex(steps, check.at, cwd);
    const edited = tools.filter((file) => !isDocPath(file.path) && editAffectsCheck(check, file.path, { abs: file.abs, roots })).map((file) => file.path);
    for (const run of runEdits) {
      if (run.at <= check.at || run.id === check.toolId) continue;
      // 同一个文件 Edit 工具记的是相对会话目录，命令提示里是相对命令当时的目录：结尾对得上算同一个。
      for (const path of run.paths) {
        if (tools.some((seen) => seen.path === path || seen.path.endsWith(`/${path}`)) || edited.includes(path)) continue;
        if (!isDocPath(path) && editAffectsCheck(check, path)) edited.push(path);
      }
    }
    return [check.toolId, edited] as const;
  }));
  const staleIds = new Set(checks.filter((check) => (staleEdits.get(check.toolId)?.length ?? 0) > 0).map((check) => check.toolId));
  const editedAfter = [...new Set(checks.flatMap((check) => staleEdits.get(check.toolId) ?? []))];
  const shown = expanded ? files : files.slice(0, PREVIEW_ROWS);
  const hidden = files.length - PREVIEW_ROWS;
  return (
    <div className="chat-turn-changes">
      {files.length > 0 && <div className="chat-turn-changes-head">
        <Icon glyph={icPencil} size={14} />
        <span>{t.chat.turnChangedFiles(files.length)}</span>
      </div>}
      {files.length > 0 && <ul className="chat-turn-changes-list">
        {shown.map((file) => {
          const cut = file.path.lastIndexOf("/");
          return (
            <li key={file.path}>
              {/* 点行照旧展开本回合的修改记录；行尾另有一个「在「更改」中查看」，跳到右侧面板里这个文件的
                  完整 diff（同 VS Code 改动清单的行尾操作）。两个分开放：不把整行变成跳转，原来的展开不受影响。 */}
              <div className="chat-turn-changes-line">
                <button type="button" className="chat-turn-changes-row" data-tip={file.path}
                  aria-expanded={openFile === file.path} aria-controls={openFile === file.path ? detailId : undefined}
                  onClick={() => setOpenFile((value) => value === file.path ? null : file.path)}>
                  <span className="chat-turn-changes-path">
                    {cut >= 0 && <span className="chat-turn-changes-dir">{file.path.slice(0, cut + 1)}</span>}
                    <span className="chat-turn-changes-name">{file.path.slice(cut + 1)}</span>
                  </span>
                  {file.added > 0 && <span className="is-add">+{file.added}</span>}
                  {file.removed > 0 && <span className="is-del">-{file.removed}</span>}
                  <span className="chat-turn-changes-caret" aria-hidden="true">›</span>
                </button>
                {reveal && (
                  <button type="button" className="chat-turn-changes-open" data-tip={t.chat.revealInChanges}
                    aria-label={`${t.chat.revealInChanges} ${file.path}`}
                    // 传工具记录里的原路径（多半是绝对路径），面板按它找仓库；file.path 是相对会话目录的显示名。
                    onClick={() => reveal(file.details[0]?.file.path ?? file.path)}>
                    <Icon glyph={icSidebarRight} size={14} />
                  </button>
                )}
              </div>
              {openFile === file.path && <div id={detailId} className="chat-turn-changes-detail" role="region" aria-label={file.path}>
                <p className="chat-tool-note">{t.chat.turnChangeHistory}</p>
                {file.details.map((detail, index) => <div className="chat-edit-card" key={`${detail.id}-${index}`}>
                  {file.details.length > 1 && <div className="chat-edit-card-head">{t.chat.turnChangeStep(index + 1, file.details.length)}</div>}
                  {!detail.confirmed && <div className="chat-tool-note">{t.chat.turnChangePending}</div>}
                  {detail.replaceAll && <div className="chat-tool-note">{t.chat.toolReplaceAll}</div>}
                  {detail.file.patch ? <div className="chat-edit-card-code"><UnifiedDiff hunks={detail.file.patch} lang={languageForPath(file.path)} /></div>
                    : detail.content != null ? <div className="chat-edit-card-code"><ToolPreview text={detail.content} lang={languageForPath(file.path)} /></div>
                    : <div className="chat-tool-note">{t.chat.turnChangeMissing}</div>}
                  {detail.file.truncated && <div className="chat-tool-note">{t.chat.toolTruncated}</div>}
                </div>)}
              </div>}
            </li>
          );
        })}
      </ul>}
      {hidden > 0 && (
        <button type="button" className="chat-turn-changes-more" aria-expanded={expanded} onClick={() => setExpanded((value) => !value)}>
          {expanded ? t.chat.turnChangedLess : t.chat.turnChangedMore(hidden)}
          <span className="chat-turn-changes-caret" aria-hidden="true">›</span>
        </button>
      )}
      <TurnChecks checks={checks} replyId={replyId} editedAfter={editedAfter} staleIds={staleIds} codeChanged={codeFiles.length > 0} />
    </div>
  );
});

/// 每条命令用命令改掉的文件（见 filesModifiedByCall），带上命令在这段调用里的位置。
function runEditsOf(steps: ToolStep[]): { at: number; id: string; paths: string[] }[] {
  const runs: { at: number; id: string; paths: string[] }[] = [];
  steps.forEach(({ call: item, result }, at) => {
    const paths = filesModifiedByCall(item, result);
    if (paths.length > 0) runs.push({ at, id: item.id, paths });
  });
  return runs;
}

/// 某个位置之后又改了哪些文件（显示用的相对路径 + 绝对路径，去重，按首次出现）。工具记的是相对路径时按会话目录补全。
function editedAfterIndex(steps: ToolStep[], after: number, cwd: string | null): { path: string; abs: string }[] {
  return collectStepFileChanges(steps.slice(after + 1), cwd).map((file) => {
    const raw = (file.details[0]?.file.path ?? file.path).replace(/\\/g, "/");
    const abs = /^(?:[A-Za-z]:)?\//.test(raw) || !cwd ? raw : `${cwd.replace(/\\/g, "/").replace(/\/+$/, "")}/${raw}`;
    return { path: file.path, abs };
  });
}

/// 提示里点名的文件一般只写文件名；同名的会认错时带上上一级目录：改了几个同名文件，或检查命令里也出现了
/// 这个名字（实拍 2026-11-24：eslint 查的是 activation-code/list/index.tsx，提示写「又改了 index.tsx」，
/// 看着像在说同一个文件）。
export function staleFileNames(paths: string[], checks: TurnCheck[], cwd: string | null = null): string[] {
  const base = (path: string) => path.slice(path.lastIndexOf("/") + 1);
  const textOf = (check: TurnCheck) => check.parts.join("\n").replace(/\\/g, "/").toLowerCase();
  const commands = checks.map(textOf).join("\n");
  return paths.map((path) => {
    const name = base(path);
    const lower = name.toLowerCase();
    const parts = path.split("/");
    const abs = normPath(/^(?:[A-Za-z]:)?\//.test(path) || !cwd ? path : `${cwd}/${path}`);
    // 命令里点名的就是这个文件不算撞名：带着同样的上一级目录，或检查跑在它所在的目录、命令里写的是相对那里的路径
    // （实拍 2026-11-24：`cd web && tsc hello.ts` 之后改了 web/hello.ts，提示多写成「web/hello.ts」）。
    const sameFile = (parts.length > 1 && commands.includes(parts.slice(-2).join("/").toLowerCase()))
      || checks.some((check) => !!check.dir && abs.startsWith(`${check.dir}/`) && textOf(check).includes(abs.slice(check.dir.length + 1)));
    const clash = paths.some((other) => other !== path && base(other).toLowerCase() === lower)
      || (!sameFile && new RegExp(`(?:^|[\\s/"'])${lower.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}(?=$|[\\s"'])`, "m").test(commands));
    return clash && parts.length > 1 ? parts.slice(-2).join("/") : name;
  });
}

const KIND_LABEL =(t: ReturnType<typeof useT>, kind: CheckKind) => t.chat.checkKind[kind];
/// 这几行检查各自跑的命令（去重，按出现先后）：「重跑 / 修」的要求里逐条列出。
const commandsOf = (checks: TurnCheck[]) => [...new Set(checks.flatMap((check) => check.parts))];

/// 提示里点名「哪些检查跑完后又改了代码」：过时行的类别，去掉之后又重跑过的（还有新鲜一行的类别不点名）。
function staleKinds(t: ReturnType<typeof useT>, checks: TurnCheck[], staleIds: Set<string>): string[] {
  const stale = new Set(checks.filter((check) => staleIds.has(check.toolId)).flatMap((check) => check.kinds));
  const fresh = new Set(checks.filter((check) => !staleIds.has(check.toolId)).flatMap((check) => check.kinds));
  const named = [...stale].filter((kind) => !fresh.has(kind));
  return (named.length ? named : [...stale]).map((kind) => KIND_LABEL(t, kind));
}

/// 检查段（对照 GitHub PR 底部的检查区）：一行一项，状态、类别、命令原文、结果。数据全部来自会话记录。
/// 点一行跳回过程里的那次命令：展开回合折叠和那一行，滚过去，看完整输出。
function TurnChecks({ checks, replyId, editedAfter, staleIds, codeChanged }: { checks: TurnCheck[]; replyId: string | null; editedAfter: string[]; staleIds: Set<string>; codeChanged: boolean }) {
  const t = useT();
  const cwd = useContext(ChatCwdContext);
  // 「已过时」「没跑」的出路：一句现成的要求填进输入框，用户看过再发（只填不发，避免误发）。
  const fill = useContext(ChatActionsContext)?.fillPrompt;
  const fillButton = (label: string, text: string) => fill && (
    <button type="button" className="chat-turn-checks-fill" data-tip={t.chat.checkFillTip} onClick={() => fill(text)}>{label}</button>
  );
  if (checks.length === 0) {
    // 改了代码却一项检查都没跑：如实写出来。只改文档不提。
    return codeChanged ? (
      <div className="chat-turn-checks-note">
        <span className="chat-turn-checks-text">{t.chat.checkNone}</span>
        {fillButton(t.chat.checkRunNow, t.chat.checkRunPrompt)}
      </div>
    ) : null;
  }
  const staleNames = staleFileNames(editedAfter, checks, cwd);
  const staleCommands = commandsOf(checks.filter((check) => staleIds.has(check.toolId)));
  // 没过、之后也没再改代码的检查：肯定还没修。没过但之后改过的可能已经修了，归到上面的「重跑」里。
  const failed = checks.filter((check) => check.status === "fail" && !staleIds.has(check.toolId));
  const failedKinds = [...new Set(failed.flatMap((check) => check.kinds))].map((kind) => KIND_LABEL(t, kind));
  const jump = (toolId: string, from: HTMLElement) => {
    // 停在底部时对话区在自动跟随：先关掉，否则展开折叠后又被钉回底部。
    from.closest(".chat-scroll")?.dispatchEvent(new Event(RELEASE_FOLLOW_EVENT));
    revealItem(toolId, [...(replyId ? [`reply:${replyId}`] : []), `tool:${toolId}`]);
    // 折叠展开要等下一帧挂载，最多等几帧再滚。滚到以后再看守一小会儿（约 20 帧）：展开引起的排版、
    // 还没派发的滚动事件都可能把自动跟随又打开、把视口钉回底部（手机页 4 次里实测 1 次），被拉走就再关一次、再滚一次。
    const scroller = from.closest<HTMLElement>(".chat-scroll");
    let tries = 0;
    let guard = 0;
    let flashed = false;
    const seek = () => {
      const target = document.querySelector<HTMLElement>(`[data-enter-id="${CSS.escape(toolId)}"]`);
      if (!target) {
        if ((tries += 1) < 10) requestAnimationFrame(seek);
        return;
      }
      const box = scroller?.getBoundingClientRect();
      const rect = target.getBoundingClientRect();
      const visible = !box || (rect.bottom > box.top && rect.top < box.bottom);
      if (!flashed || !visible) {
        scroller?.dispatchEvent(new Event(RELEASE_FOLLOW_EVENT));
        // 瞬时滚过去：平滑滚动的头几帧还在底部附近，滚动事件会把自动跟随又判回「在底部」，被钉回去。
        target.scrollIntoView({ block: "center", behavior: "instant" });
      }
      if (!flashed) {
        flashed = true;
        target.classList.remove("is-flash");
        void target.offsetWidth;
        target.classList.add("is-flash");
      }
      if ((guard += 1) < 20) requestAnimationFrame(seek);
    };
    requestAnimationFrame(seek);
  };
  return (
    <>
      <ul className={"chat-turn-checks" + (codeChanged || editedAfter.length ? "" : " is-only")} aria-label={t.chat.checkTitle}>
        {checks.map((check) => {
          const label = [...new Set(check.kinds)].map((kind) => KIND_LABEL(t, kind)).join(" + ");
          const stale = staleIds.has(check.toolId);
          const result = t.chat.checkResult(check.note) + (stale ? ` · ${t.chat.checkStaleTag}` : "");
          return (
            <li key={`${check.toolId}:${check.keys.join()}`}>
              <button type="button" className={`chat-turn-check is-${check.status}` + (stale ? " is-stale" : "")} data-tip={check.command}
                aria-label={`${label} ${result} · ${t.chat.checkJump}`} onClick={(event) => jump(check.toolId, event.currentTarget)}>
                <span className="chat-turn-check-icon" aria-hidden="true">{stale && check.status === "pass" ? "!" : check.status === "pass" ? "✓" : check.status === "fail" ? "✕" : "?"}</span>
                <span className="chat-turn-check-kind">{label}</span>
                {/* 几段分开列，不拼成 `a && b`：原命令里可能是 `;` 或 `||`，拼错了反而误导。 */}
                <code className="chat-turn-check-cmd">{[...new Set(check.parts)].join(" · ")}</code>
                <span className="chat-turn-check-result">{result}</span>
              </button>
            </li>
          );
        })}
      </ul>
      {failed.length > 0 && fill && (
        <div className="chat-turn-checks-note is-err">
          <span className="chat-turn-checks-text">{t.chat.checkFailed(failedKinds)}</span>
          {fillButton(t.chat.checkFix, t.chat.checkFixPrompt(commandsOf(failed)))}
        </div>
      )}
      {editedAfter.length > 0 && (
        <div className="chat-turn-checks-note is-warn">
          <span className="chat-turn-checks-text">{t.chat.checkStale(staleKinds(t, checks, staleIds), staleNames)}</span>
          {fillButton(t.chat.checkRerun, t.chat.checkRerunPrompt(editedAfter, staleCommands))}
        </div>
      )}
    </>
  );
}
