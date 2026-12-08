import { memo, useContext, useId, useState } from "react";
import type { ChatItem } from "../../api";
import { useT } from "../../i18n";
import { ChatCwdContext, editOutcome, relativize, UnifiedDiff } from "./ToolActivity";
import { ToolPreview } from "./ToolPreview";
import { languageForPath } from "./highlight";
import { toolStepsOfChat, type ToolStep } from "./toolSteps";
import { Icon } from "../../icons/Icon";
import { icFileText } from "../../icons/glyphs.chat";
import { RevealChangeContext } from "./panelReveal";

/// 先露出的文件数，其余收进「再显示 N 个」。
const FILE_LIMIT = 4;

type FileChange = { path: string; added: number; removed: number; deleted: boolean; details: {
  id: string;
  file: ReturnType<typeof editOutcome>["files"][number];
  content: string | null;
  replaceAll: boolean;
  confirmed: boolean;
}[] };

/// 按文件汇总一段回复里的 Edit/Write：同一文件多次编辑合并成一行、增删累加，按增删总行数降序。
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
      const entry = byPath.get(key) ?? { path, added: 0, removed: 0, deleted: false, details: [] };
      entry.added += file.delta?.added ?? 0;
      entry.removed += file.delta?.removed ?? 0;
      // 以最后一次为准：删了又重新写出来的不算删除。
      entry.deleted = file.op === "delete";
      entry.details.push({ id: item.id, file, content: outcome.detail?.kind === "write" ? outcome.detail.content : null,
        replaceAll: outcome.detail?.kind === "edit" && outcome.detail.replace_all, confirmed: !!result });
      byPath.set(key, entry);
    }
  }
  return [...byPath.values()].sort((a, b) => b.added + b.removed - a.added - a.removed);
}

/// 文件类型：扩展名大写（TSX、MD），没有扩展名时为空。
function fileType(path: string): string {
  const name = path.slice(path.lastIndexOf("/") + 1);
  const dot = name.lastIndexOf(".");
  return dot > 0 && dot < name.length - 1 ? name.slice(dot + 1).toUpperCase() : "";
}

/// 回复末尾的「N 个文件已修改」卡片：只列这一轮改了哪些文件（2026-12-05 用户要求整块照 Orca 的回合改动汇总
/// 来做）。原先的「本轮检查」段（类型检查 / 测试结果、「让 Agent 修复」等提示）已去掉：用户嫌它制造焦虑。
export const TurnChanges = memo(function TurnChanges({ items }: { items: ChatItem[] }) {
  return <TurnChangesView steps={toolStepsOfChat(items)} replyId={items[0]?.id ?? null} />;
});

/// 改动汇总本体：只认这一段的工具调用（带回执）。终端会话经上面的 TurnChanges 从 ChatItem 换，
/// 对话会话的新时间线从日志条目直接拼（chatsession/turns/tails.tsx）。
export const TurnChangesView = memo(function TurnChangesView({ steps }: {
  steps: ToolStep[];
  /** 旧调用方还在传；检查段去掉后不再用到。 */
  replyId?: string | null;
}) {
  const t = useT();
  const cwd = useContext(ChatCwdContext);
  const [showAll, setShowAll] = useState(false);
  // 展开状态记在卡片上、按路径认：回复进行中每来一次编辑都会重排，正在看的文件掉出前 4 个时
  // 仍照常列出、保持展开，不被收进「再显示 N 个」把看了一半的 diff 拿走。
  const [openPaths, setOpenPaths] = useState<ReadonlySet<string>>(() => new Set());
  const files = collectStepFileChanges(steps, cwd);
  if (files.length === 0) return null;
  const added = files.reduce((sum, file) => sum + file.added, 0);
  const removed = files.reduce((sum, file) => sum + file.removed, 0);
  const partial = files.some((file) => file.details.some((detail) => detail.file.truncated));
  const shown = showAll ? files : files.filter((file, index) => index < FILE_LIMIT || openPaths.has(pathKey(file.path)));
  const hidden = files.length - shown.length;
  return (
    <div className="chat-turn-changes">
      <div className="chat-turn-changes-head">
        <span className="chat-turn-changes-count">{t.chat.turnChangedFiles(files.length)}</span>
        <LineCounts added={added} removed={removed} />
        {partial && <span>{t.chat.turnChangedPartial}</span>}
      </div>
      <ul className="chat-turn-changes-list">
        {shown.map((file) => {
          const key = pathKey(file.path);
          return <FileRow key={key} file={file} open={openPaths.has(key)} onToggle={() => setOpenPaths((current) => {
            const next = new Set(current);
            if (!next.delete(key)) next.add(key);
            return next;
          })} />;
        })}
      </ul>
      {hidden > 0 && (
        <button type="button" className="chat-turn-changes-more" onClick={() => setShowAll(true)}>
          {t.chat.turnChangedMore(hidden)}
        </button>
      )}
    </div>
  );
});

/// 与 collectStepFileChanges 合并同一文件时同一口径（不分大小写）。
function pathKey(path: string): string {
  return path.toLowerCase();
}

function LineCounts({ added, removed }: { added: number; removed: number }) {
  if (added <= 0 && removed <= 0) return null;
  return (
    <span className="chat-turn-changes-counts">
      {added > 0 && <span className="is-add">+{added}</span>}
      {removed > 0 && <span className="is-del">-{removed}</span>}
    </span>
  );
}

/// 一行一个文件：左边箭头展开这一轮对它的每次修改；点行本身到右侧「更改」看这个文件现在的完整 diff。
/// 手机远程页没有右侧面板（不给 reveal），整行就是展开开关，免得只剩一个小箭头可点。删掉的文件没东西可看，只能展开。
function FileRow({ file, open, onToggle }: { file: FileChange; open: boolean; onToggle: () => void }) {
  const t = useT();
  const reveal = useContext(RevealChangeContext);
  const detailId = useId();
  const cut = file.path.lastIndexOf("/");
  const name = file.path.slice(cut + 1);
  const type = fileType(file.path);
  const toggle = onToggle;
  const caret = <span className={"chat-turn-changes-caret" + (open ? " is-open" : "")} aria-hidden="true">›</span>;
  const body = (
    <>
      <span className="chat-turn-changes-icon" aria-hidden="true"><Icon glyph={icFileText} size={12} /></span>
      <span className="chat-turn-changes-name">{name}</span>
      {/* 目录靠右、先被截断，文件名其次，增删数和类型始终完整。 */}
      <span className="chat-turn-changes-dir">{cut >= 0 ? file.path.slice(0, cut + 1) : ""}</span>
      <span className="chat-turn-changes-meta">
        <LineCounts added={file.added} removed={file.removed} />
        {(file.deleted || type) && <span>· {file.deleted ? t.chat.turnChangeDeleted : type}</span>}
      </span>
    </>
  );
  const canReveal = !!reveal && !file.deleted;
  return (
    <li>
      <div className="chat-turn-changes-line">
        {canReveal ? (
          <>
            <button type="button" className="chat-turn-changes-toggle" aria-expanded={open} aria-controls={open ? detailId : undefined}
              aria-label={t.chat.turnShowDiff(file.path)} onClick={toggle}>{caret}</button>
            {/* 传工具记录里的原路径（多半是绝对路径），面板按它找仓库；file.path 是相对会话目录的显示名。 */}
            <button type="button" className="chat-turn-changes-row" data-tip={t.chat.revealInChanges}
              aria-label={`${t.chat.revealInChanges} ${file.path}`} onClick={() => reveal(file.details[0]?.file.path ?? file.path)}>
              {body}
            </button>
          </>
        ) : (
          <button type="button" className="chat-turn-changes-row" data-tip={file.path} aria-expanded={open}
            aria-controls={open ? detailId : undefined} aria-label={t.chat.turnShowDiff(file.path)} onClick={toggle}>
            <span className="chat-turn-changes-toggle" aria-hidden="true">{caret}</span>
            {body}
          </button>
        )}
      </div>
      {open && <div id={detailId} className="chat-turn-changes-detail" role="region" aria-label={file.path}>
        {file.details.map((detail, index) => <div className="chat-edit-card" key={`${detail.id}-${index}`}>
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
}
