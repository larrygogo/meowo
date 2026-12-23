import { useState, type ReactNode } from "react";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icCheck, icRefresh, icSearch } from "../../icons/glyphs";
import { icCopy } from "../../icons/glyphs.chat";
import { icArrowLeft } from "../../icons/glyphs.scm";
import { useFlash } from "../../hooks/useFlash";
import "./gitTools.css";

export function GitToolHeader({ title, context, onBack, refresh, busy }: {
  title: string; context?: string; onBack: () => void; refresh: () => void; busy?: boolean;
}) {
  const t = useT();
  return (
    <div className="git-tool-head">
      <button type="button" autoFocus className="scm-icon-btn" aria-label={t.chat.diffBack} data-tip={t.chat.diffBack} onClick={onBack}>
        <Icon glyph={icArrowLeft} size={16} />
      </button>
      <h2 data-tip={title}>{title}</h2>
      {context && <span className="git-tool-context" data-tip={context}>{context}</span>}
      <button type="button" className="scm-icon-btn" aria-label={t.chat.gitRefresh} data-tip={t.chat.gitRefresh}
        aria-disabled={busy || undefined} onClick={() => { if (!busy) refresh(); }}>
        <Icon glyph={icRefresh} size={14} />
      </button>
    </div>
  );
}

export function GitSearch({ label, placeholder, value, onChange, children }: {
  label: string; placeholder?: string; value: string; onChange: (value: string) => void; children?: ReactNode;
}) {
  return (
    <div className="git-tool-search">
      <label>
        <Icon glyph={icSearch} size={14} />
        <input type="search" className="chat-diff-search" value={value} aria-label={label} placeholder={placeholder ?? label} data-tip={placeholder ? label : undefined}
          onChange={(e) => onChange(e.target.value)} />
      </label>
      {children}
    </div>
  );
}

export function CommitId({ oid }: { oid: string }) {
  const t = useT();
  const { shown, flash } = useFlash();
  const [failed, setFailed] = useState(false);
  const label = shown ? t.chat.codeCopied : t.chat.gitCopyId;
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(oid);
      setFailed(false);
      flash();
    } catch {
      setFailed(true);
    }
  };
  return <>
    <button type="button" className="git-commit-id git-tool-action" aria-label={label} data-tip={shown ? label : oid} onClick={() => void copy()}>
      {oid.slice(0, 8)}<Icon glyph={shown ? icCheck : icCopy} size={12} />
    </button>
    {failed && <span role="alert" className="scm-empty is-error">{t.chat.gitCopyFailed}</span>}
  </>;
}

export function GitMore({ onClick }: { onClick: () => void }) {
  const t = useT();
  return <button type="button" className="git-tool-action git-load-more" onClick={onClick}>{t.chat.gitLoadMore}</button>;
}
