export type ModelEffort = {
  levels: readonly string[];
  current: string;
  busy?: boolean;
  onPick: (level: string) => void;
};

export function effortLabel(level: string): string {
  return level === "xhigh" ? "XHigh" : level.charAt(0).toUpperCase() + level.slice(1);
}

export function EffortChoices({ label, levels, current, busy, onPick, followLabel }: ModelEffort & {
  label: string;
  followLabel?: string;
}) {
  const options = followLabel ? ["", ...levels] : levels;
  const focusIndex = Math.max(0, options.indexOf(current));
  return (
    <div className="chat-model-effort-seg" role="radiogroup" aria-label={label} aria-busy={busy || undefined}>
      {options.map((level, index) => (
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
            const next = (index + (previous ? -1 : 1) + options.length) % options.length;
            event.currentTarget.parentElement?.querySelectorAll("button")[next]?.focus();
            onPick(options[next]);
          }}
        >
          {level ? effortLabel(level) : followLabel}
        </button>
      ))}
    </div>
  );
}
