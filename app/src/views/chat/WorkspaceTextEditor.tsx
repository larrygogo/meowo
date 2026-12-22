import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { openWorkspaceText, readWorkspacePage, saveWorkspacePages, saveWorkspaceText } from "../../api";
import type { WorkspaceTextIndexDto } from "../../generated/contracts/WorkspaceTextIndexDto";
import { useFlash } from "../../hooks/useFlash";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { AppModal } from "../AppModal";

// 预览保持原文。把连续多行放进一个文本节点，只有要定位的那一行单独标出。
export function PlainTextPreview({ text, line, wrap }: { text: string; line: number | null; wrap: boolean }) {
  const target = useRef<HTMLDivElement>(null);
  const blocks = useMemo(() => {
    const rows: ReactNode[] = [];
    let start = 0;
    let number = 1;
    while (start < text.length) {
      const first = number;
      let end = start;
      do {
        const newline = text.indexOf("\n", end);
        end = newline < 0 ? text.length : newline + 1;
        number++;
      } while (end < text.length && number - first < 256 && first !== line && number !== line);
      const value = text.slice(start, text[end - 1] === "\n" ? end - 1 : end);
      rows.push(first === line
        ? <div key={first} className="is-target" ref={target}><span className="chat-diff-code">{value || " "}</span></div>
        : <div key={first} style={{ containIntrinsicBlockSize: "auto " + (number - first) + "lh" }}>{value || " "}</div>);
      start = end;
    }
    return rows;
  }, [text, line]);
  useEffect(() => { target.current?.scrollIntoView?.({ block: "center" }); }, [blocks]);
  return (
    <div className="chat-diff-scroll">
      <pre className={"chat-diff-text" + (wrap ? " is-wrap" : "")}>{blocks}</pre>
    </div>
  );
}

// null 表示预览不完整。禁止把截断的内容当成编辑原文。
export type EditRequest = { rel: string; original: string | null };
type Section = { number: number; initial: string; fromDisk: boolean };

function SectionNav({ current, total, blocked, go }: {
  current: number; total: number; blocked: boolean; go: (page: number) => void;
}) {
  const t = useT();
  const [value, setValue] = useState(String(current + 1));
  const button = (label: string, page: number) => {
    const off = blocked || page < 0 || page >= total || page === current;
    return (
      <button type="button" className="ns-btn" aria-disabled={off || undefined} onClick={() => { if (!off) go(page); }}>
        {label}
      </button>
    );
  };
  return (
    <div className="workspace-pages">
      {button(t.chat.filesFirstPart, 0)}
      {button(t.chat.filesPrevPart, current - 1)}
      <input type="number" className="ns-input" aria-label={t.chat.filesGoPart} min={1} max={total} value={value}
        readOnly={blocked} onChange={(e) => setValue(e.target.value)} onKeyDown={(e) => {
          if (e.key !== "Enter" || e.nativeEvent.isComposing || blocked) return;
          const n = Number(value);
          if (Number.isInteger(n) && n >= 1 && n <= total) go(n - 1);
          else setValue(String(current + 1));
        }} onBlur={() => setValue(String(current + 1))} />
      <span>/ {total}</span>
      {button(t.chat.filesNextPart, current + 1)}
      {button(t.chat.filesLastPart, total - 1)}
      <span>{t.chat.filesPartHint}</span>
    </div>
  );
}

export function TextEditor({ cwd, request: { rel, original }, onClose, onSaved }: {
  cwd: string; request: EditRequest; onClose: () => void; onSaved: (text: string | null) => void;
}) {
  const t = useT();
  const { shown: copied, flash: copiedDraft } = useFlash();
  const [loadError, setLoadError] = useState<unknown>(null);
  const [index, setIndex] = useState<WorkspaceTextIndexDto | null>(null);
  const [section, setSection] = useState<Section | null>(
    original === null ? null : { number: 0, initial: original, fromDisk: true },
  );
  const [busy, setBusy] = useState<"read" | "save" | null>(null);
  const [discard, setDiscard] = useState(false);
  const [error, setError] = useState("");
  const field = useRef<HTMLTextAreaElement>(null);
  const drafts = useRef(new Map<number, string>());
  const [typed, setTyped] = useState(false);
  const [hasDrafts, setHasDrafts] = useState(false);
  const dirty = typed || hasDrafts;
  const many = !!index && index.pages.length > 1;

  useEffect(() => {
    if (original !== null) return;
    let active = true;
    openWorkspaceText(cwd, rel).then((data) => {
      if (!active) return;
      setIndex(data);
      setSection({ number: 0, initial: data.text, fromDisk: true });
    }, (reason) => { if (active) setLoadError(reason); });
    return () => { active = false; };
  }, [cwd, rel, original]);

  // 输入交给原生文本框处理。仅翻段、退出、保存时读取整段内容，避免每个按键复制大字符串。
  const collect = () => {
    if (typed && section && field.current) {
      const value = field.current.value;
      if (section.fromDisk && value === section.initial.replace(/\r\n?/g, "\n")) drafts.current.delete(section.number);
      else drafts.current.set(section.number, value);
      setTyped(false);
      setHasDrafts(drafts.current.size > 0);
    }
    return drafts.current;
  };
  const go = async (page: number) => {
    if (!index || busy || discard || page === section?.number || !index.pages[page]) return;
    const cached = collect().get(page);
    setBusy("read");
    setError("");
    try {
      const initial = cached ?? (page === 0 ? index.text : await readWorkspacePage(cwd, rel, index.pages[page], index.gbk));
      setSection({ number: page, initial, fromDisk: cached === undefined });
    } catch (e) {
      setError(formatBackendError(e, t.locale));
    } finally {
      setBusy(null);
    }
  };
  const close = () => {
    if (busy) return;
    if (collect().size > 0) setDiscard(!discard);
    else onClose();
  };
  const save = async () => {
    if (busy || !dirty || discard || !section) return;
    const changes = collect();
    if (!changes.size) return;
    setBusy("save");
    setError("");
    try {
      if (index) {
        await saveWorkspacePages(cwd, rel, index.revision, index.gbk, [...changes]);
        onSaved(null);
      } else if (original !== null) {
        onSaved(await saveWorkspaceText(cwd, rel, original, changes.get(0) ?? original));
      }
    } catch (e) {
      setError(formatBackendError(e, t.locale));
      setBusy(null);
    }
  };
  return (
    <AppModal label={t.chat.filesEdit} className="workspace-editor" onClose={close} onKeyDown={(e) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s" && !e.nativeEvent.isComposing) {
        e.preventDefault();
        void save();
      }
    }}>
      <div className="chat-modal-title">{t.chat.filesEdit}</div>
      <div className="workspace-path">{rel}</div>
      {many && section && <SectionNav key={"nav-" + section.number} current={section.number} total={index.pages.length}
        blocked={!!busy || discard} go={(page) => void go(page)} />}
      {loadError != null && <div role="alert" className="scm-empty is-error">{formatBackendError(loadError, t.locale)}</div>}
      {((!section && loadError == null) || busy === "read") && <div role="status" className="scm-empty">{t.chat.filesEditorLoading}</div>}
      {section && <textarea key={section.number} ref={field} className="ns-input workspace-source" wrap="off"
        aria-label={rel} autoFocus spellCheck={false} defaultValue={section.initial} readOnly={!!busy || discard}
        onChange={() => { if (!typed) setTyped(true); }} />}
      {error && <div role="alert" className="scm-empty is-error">{error}</div>}
      {error && section && <button type="button" className="chat-user-action" onClick={() => {
        if (field.current) navigator.clipboard?.writeText(field.current.value).then(copiedDraft, () => {});
      }}>{copied ? t.chat.codeCopied : many ? t.chat.filesCopyPart : t.chat.filesCopyAll}</button>}
      {discard && <div className="scm-discard-note">{t.chat.filesUnsaved}</div>}
      <div className="chat-modal-actions">
        <button type="button" className="ns-btn" aria-disabled={!!busy || undefined} onClick={close}>
          {discard ? t.chat.filesKeepEditing : t.newSession.cancel}
        </button>
        {discard
          ? <button type="button" className="ns-btn is-danger" onClick={onClose}>{t.chat.filesDiscardDraft}</button>
          : <button type="button" className="ns-btn btn-primary" aria-disabled={!!busy || !dirty || undefined}
              onClick={() => void save()}>{busy === "save" ? t.chat.wsEditorSaving : t.chat.filesSave}</button>}
      </div>
    </AppModal>
  );
}
