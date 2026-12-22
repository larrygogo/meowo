import { useRef, useState } from "react";

export type ModelEffort = {
  levels: readonly string[];
  current: string;
  busy?: boolean;
  onPick: (level: string) => void;
};

export function effortLabel(level: string): string {
  return level === "xhigh" ? "XHigh" : level.charAt(0).toUpperCase() + level.slice(1);
}

export function EffortSlider({ label, current, levels, busy, onPick }: ModelEffort & { label: string }) {
  const [preview, setPreview] = useState<number>();
  const dragging = useRef(false);
  const index = preview ?? Math.max(0, levels.indexOf(current));
  const value = preview === undefined ? current : levels[index];
  // 拖过多个刻度只提交最后一次，避免重复重启 CLI。
  const commit = (next: number) => {
    if (!busy && levels[next] && levels[next] !== current) onPick(levels[next]);
    dragging.current = false;
    setPreview(undefined);
  };
  return <>
    <span className="model-effort-value">{effortLabel(value)}</span>
    <div className="model-effort-range">
      <div className="model-effort-track" aria-hidden="true">
        <span style={{ width: ((index * 100) / (levels.length - 1)) + "%" }} />
        {levels.map((level) => <i key={level} />)}
      </div>
      <input type="range" min={0} max={levels.length - 1} step={1} value={index}
        aria-label={label} aria-valuetext={effortLabel(value)} aria-disabled={busy || undefined}
        onPointerDown={(event) => {
          if (busy) { event.preventDefault(); return; }
          if (event.button !== 0) return;
          event.currentTarget.setPointerCapture(event.pointerId);
          dragging.current = true;
        }}
        onChange={(event) => {
          if (busy) return;
          const next = event.currentTarget.valueAsNumber;
          if (dragging.current) setPreview(next);
          else commit(next);
        }}
        onPointerUp={(event) => { if (dragging.current) commit(event.currentTarget.valueAsNumber); }}
        onLostPointerCapture={() => { dragging.current = false; setPreview(undefined); }}
        onKeyDown={(event) => {
          if (event.key === "Escape" || event.key === "Tab") return;
          event.stopPropagation();
          if (busy) event.preventDefault();
        }}
      />
    </div>
  </>;
}

export function EffortChoices({ label, levels, current, busy, onPick }: ModelEffort & { label: string }) {
  const focusIndex = Math.max(0, levels.indexOf(current));
  return (
    <div className="chat-model-effort-seg" role="radiogroup" aria-label={label} aria-busy={busy || undefined}>
      {levels.map((level, index) => (
        <button
          type="button"
          key={level}
          role="radio"
          aria-checked={current === level}
          tabIndex={focusIndex === index ? 0 : -1}
          className={current === level ? "is-active" : undefined}
          aria-disabled={busy || undefined}
          onClick={() => { if (current !== level && !busy) onPick(level); }}
          onKeyDown={(event) => {
            const previous = event.key === "ArrowLeft" || event.key === "ArrowUp";
            if (!previous && event.key !== "ArrowRight" && event.key !== "ArrowDown") return;
            // 菜单也用方向键选模型，焦点在档位上时只切换档位。
            event.preventDefault();
            event.stopPropagation();
            if (busy) return;
            const next = (index + (previous ? -1 : 1) + levels.length) % levels.length;
            event.currentTarget.parentElement?.querySelectorAll("button")[next]?.focus();
            onPick(levels[next]);
          }}
        >
          {effortLabel(level)}
        </button>
      ))}
    </div>
  );
}
