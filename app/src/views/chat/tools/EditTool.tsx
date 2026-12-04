import { memo, useContext, type MouseEvent } from "react";
import { useT } from "../../../i18n";
import { ToolDisclosure } from "../ToolDisclosure";
import { toolShortName } from "../ToolIcon";
import { ToolPreview } from "../ToolPreview";
import { ChatCwdContext, editOutcome, relativize, UnifiedDiff, type FileEdit } from "../ToolActivity";
import { ToolBodyText } from "./ToolBodyText";
import { languageForPath } from "../highlight";
import { copyPlainText } from "../clipboard";
import { Icon, type Glyph } from "../../../icons/Icon";
import { icCopy, icFileMinus, icFilePlus } from "../../../icons/glyphs.chat";
import { RevealChangeContext } from "../panelReveal";
import type { ToolCall, ToolOutcome } from "../toolSteps";

type Delta = { added: number; removed: number } | null;

/** 一个文件这次被做了什么：动作词与图标都按它来（做法取自 Orca 的文件修改卡，MIT）。 */
function fileOp(file: FileEdit | undefined): "add" | "delete" | "move" | null {
  if (!file) return null;
  if (file.op === "delete") return "delete";
  if (file.from) return "move";
  return null;
}

/** 文件名在前、目录淡色跟在后面：一眼认出是哪个文件，目录只用来区分同名文件。完整路径放悬停提示。 */
function FileLabel({ path, cwd }: { path: string; cwd: string | null }) {
  const rel = relativize(path, cwd).replace(/\\/g, "/");
  const cut = rel.lastIndexOf("/");
  return (
    <span className="chat-edit-file" title={rel}>
      <span className="chat-edit-name">{cut >= 0 ? rel.slice(cut + 1) : rel}</span>
      {cut > 0 && <span className="chat-edit-dir">{rel.slice(0, cut)}</span>}
    </span>
  );
}

function DeltaView({ value }: { value: Delta }) {
  if (!value || (value.added <= 0 && value.removed <= 0)) return null;
  return (
    <span className="chat-tool-delta">
      {value.added > 0 && <span className="is-add">+{value.added}</span>}
      {value.removed > 0 && <span className="is-del">-{value.removed}</span>}
    </span>
  );
}

/// Edit/Write/补丁：收起时一行「动作 + 文件名 + 目录 + 增删」；展开直接是差异，不再重复一遍路径。
/// 差异区限高、在框里滚动，长 diff 不把整段对话顶走（此前没有上限，40 行的修改展开就占满一屏）。
/// 一次补丁改几个文件：行上写「N 个文件」，展开后每个文件一小节，各有动作、文件名、增删和差异。
export const EditTool = memo(function EditTool({ item, result }: { item: ToolCall; result?: ToolOutcome }) {
  const t = useT();
  const cwd = useContext(ChatCwdContext);
  // 文件名可点：跳到右侧面板「更改」里这个文件的 diff。手机远程页没有面板，保持纯文字。
  const reveal = useContext(RevealChangeContext);
  const { detail, path, patch, delta, files } = editOutcome(item, result);
  const failed = !!result?.is_error;
  const multi = files.length > 1;
  const single = files[0];
  // 动作词：失败 > 删除/改名/新建（补丁里明确是新建的）> 后端的类别（写入/编辑）。
  // Claude 的 Write 不一定是新建（可能覆盖），照旧叫「写入」。
  const op = multi ? null : fileOp(single) ?? (item.detail?.kind === "patch" && single?.op === "add" ? "add" : null);
  const kind = item.kind === "write" ? "write" : "edit";
  const verb = failed ? t.chat.editOp.failed : op ? t.chat.editOp[op] : toolShortName(item.name, kind, t);
  const glyph: Glyph | undefined = op === "add" ? icFilePlus : op === "delete" ? icFileMinus : undefined;

  const nameView = (file: FileEdit) => {
    const label = <FileLabel path={file.path} cwd={cwd} />;
    if (!reveal || file.op === "delete") return label;
    // 在 <summary> 里：拦下默认的展开/收起，只做跳转。
    const open = (event: MouseEvent) => { event.preventDefault(); event.stopPropagation(); reveal(file.path); };
    return <button type="button" className="chat-edit-link" data-tip={t.chat.revealInChanges} aria-label={`${t.chat.revealInChanges} ${file.path}`} onClick={open}>{label}</button>;
  };
  const renamed = (file: FileEdit) => file.from && (
    <span className="chat-edit-from" title={relativize(file.from, cwd).replace(/\\/g, "/")}>
      <s>{relativize(file.from, cwd).replace(/\\/g, "/").split("/").pop()}</s> →
    </span>
  );

  const preview = patch ? <UnifiedDiff hunks={patch} lang={languageForPath(path)} />
    : detail?.kind === "write" ? <ToolPreview text={detail.content} lang={languageForPath(path)} truncated={detail.truncated} />
    : null;
  // 改失败：先说为什么没改成，原本要改的内容放在下面、压暗，免得看着像已经改上了。
  const errorFirst = failed || !!result?.interrupted || !result;

  return (
    <ToolDisclosure
      item={item}
      result={result}
      glyph={glyph}
      summary={
        <>
          <span className="chat-tool-verb" data-kind={kind}>{verb}</span>
          {multi
            ? <span className="chat-tool-summary">{t.chat.editFiles(files.length)}</span>
            : single
              ? <span className="chat-tool-summary chat-edit-summary">{renamed(single)}{nameView(single)}</span>
              : <span className="chat-tool-summary">{path}</span>}
          {/* 没改成就没有增删：行上不挂 +N -M，免得看着像改上了。 */}
          {!failed && <DeltaView value={delta} />}
        </>
      }
      body={
        <>
          {errorFirst && <ToolBodyText result={result} />}
          {multi ? files.map((file) => {
            const each = fileOp(file) ?? (file.op === "add" ? "add" : null);
            return (
              <section className="chat-edit-file-block" key={file.path}>
                <div className="chat-edit-file-head">
                  <span className="chat-edit-file-verb">{each ? t.chat.editOp[each] : t.chat.toolShortNames.edit}</span>
                  {renamed(file)}
                  {nameView(file)}
                  <DeltaView value={file.delta} />
                  <button type="button" className="chat-edit-card-copy" aria-label={t.chat.diffCopyPath} data-tip={t.chat.diffCopyPath} onClick={() => void copyPlainText(file.path)}>
                    <Icon glyph={icCopy} size={12} />
                  </button>
                </div>
                {file.patch && <div className={"chat-edit-card-code is-diff" + (failed ? " is-attempt" : "")}><UnifiedDiff hunks={file.patch} lang={languageForPath(file.path)} /></div>}
                {file.truncated && <div className="chat-tool-note">{t.chat.toolTruncated}</div>}
              </section>
            );
          }) : (
            <>
              {detail?.kind === "edit" && detail.replace_all && <div className="chat-tool-note">{t.chat.toolReplaceAll}</div>}
              {preview && <div className={"chat-edit-card-code" + (patch ? " is-diff" : "") + (failed ? " is-attempt" : "")}>{preview}</div>}
              {single?.truncated && patch && <div className="chat-tool-note">{t.chat.toolTruncated}</div>}
            </>
          )}
          {!errorFirst && !preview && !multi && <ToolBodyText result={result} />}
        </>
      }
    />
  );
});
