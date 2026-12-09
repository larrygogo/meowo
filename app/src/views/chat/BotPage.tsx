// bot 设置页（任务 20261209-meowo-bots 第一期）：对话窗主区整页，和会话管理同一种页头。
// 三块：人设（保存是这一页唯一的主按钮）、记忆（日期 + 正文，悬停露出删除）、最近修改（每条可撤销）。
// 文件都由 Meowo 管（bots.rs），这里只调命令；改动从下次开会话起生效。
import { useCallback, useEffect, useState } from "react";
import { Icon } from "../../icons/Icon";
import { icPencil, icRotateCcw, icTrash } from "../../icons/glyphs";
import { icChevronLeft, icSparkles } from "../../icons/glyphs.chat";
import { useT } from "../../i18n";
import type { Dict } from "../../i18n/zh";
import { formatBackendError } from "../../i18n/errors";
import { fmtAgo } from "../sticker/helpers";
import { useAgents } from "../../useAgents";
import { botDetail, forgetBotMemory, undoBotChange, updateBot, useBots, type BotDetail } from "../../bots";
import type { BotChangeDto } from "../../generated/contracts/BotChangeDto";
import { AgentLine, BotAvatar } from "./BotParts";

const MEMORY_PREVIEW = 30;

function changeTitle(t: Dict, c: BotChangeDto): string {
  switch (c.kind) {
    case "agent":
      if (c.file === "SOUL.md") return t.bots.agentSoul;
      return c.removed.length === 0 ? t.bots.agentAdded(c.added.length) : t.bots.agentEdited;
    case "restore": return t.bots.restored(c.added.length);
    case "forget": return t.bots.forgot(c.removed.length);
    case "soul": return t.bots.soulEdited;
  }
}

const CHANGE_ICON = { agent: icSparkles, restore: icRotateCcw, forget: icTrash, soul: icPencil } as const;

/** 记忆行的日期：今年的写「12月8日」，往年带年份。 */
function memoryDate(date: string | null, locale: string): string {
  if (!date) return "";
  const d = new Date(`${date}T00:00:00`);
  if (Number.isNaN(d.getTime())) return date;
  const sameYear = d.getFullYear() === new Date().getFullYear();
  return d.toLocaleDateString(locale, sameYear ? { month: "short", day: "numeric" } : { year: "numeric", month: "short", day: "numeric" });
}

export function BotPage({ id, onBack, onOpenSession }: {
  id: string;
  onBack: () => void;
  onOpenSession: () => void;
}) {
  const t = useT();
  const agentNameOf = useAgents().name;
  // 名册变了（会话里 agent 记了新的、别处改了名）就重读详情：bots-changed 由后端在每次改动后发。
  const bots = useBots();
  const [detail, setDetail] = useState<BotDetail | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [soul, setSoul] = useState("");
  const [savedSoul, setSavedSoul] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [showAll, setShowAll] = useState(false);

  const apply = useCallback((d: BotDetail, resetSoul: boolean) => {
    setDetail(d);
    setSavedSoul(d.soul.trim());
    if (resetSoul) setSoul(d.soul.trim());
  }, []);

  const load = useCallback((resetSoul: boolean) => {
    botDetail(id)
      .then((d) => { setLoadError(null); apply(d, resetSoul); })
      .catch((e) => setLoadError(formatBackendError(e, t.locale)));
  }, [id, apply, t.locale]);

  useEffect(() => { load(true); }, [load]);
  // 名册每次重拉都是新数组（bots-changed：回合结束对过账、别处改过）：跟着重读，但不冲掉正在编辑的人设草稿。
  useEffect(() => { if (detail) load(false); }, [bots]); // eslint-disable-line react-hooks/exhaustive-deps

  const run = async (op: () => Promise<BotDetail>, resetSoul = false) => {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      apply(await op(), resetSoul);
    } catch (e) {
      setError(formatBackendError(e, t.locale));
      load(false);
    } finally {
      setBusy(false);
    }
  };

  if (!detail) {
    return (
      <div className="session-admin bot-page">
        <header className="sa-head" data-tauri-drag-region>
          <button type="button" className="sa-back" aria-label={t.bots.back} data-tip={t.bots.back} onClick={onBack}><Icon glyph={icChevronLeft} size={16} /></button>
        </header>
        {loadError && (
          <div className="chat-sidebar-empty is-error">
            {t.bots.loadFailed}：{loadError}
            <button type="button" className="chat-sidebar-retry" onClick={() => load(true)}>{t.bots.retry}</button>
          </div>
        )}
      </div>
    );
  }

  const { bot } = detail;
  const dirty = soul.trim() !== savedSoul;
  const memory = showAll ? detail.memory : detail.memory.slice(0, MEMORY_PREVIEW);
  return (
    <div className="session-admin bot-page" data-testid="bot-page">
      <header className="sa-head" data-tauri-drag-region>
        <button type="button" className="sa-back" aria-label={t.bots.back} data-tip={t.bots.back} onClick={onBack}><Icon glyph={icChevronLeft} size={16} /></button>
        <BotAvatar bot={bot} size="md" />
        <h1 className="sa-title">{bot.name}</h1>
        <AgentLine id={bot.agent} name={agentNameOf(bot.agent)} />
        <span className="bot-flex" />
        <button type="button" className="ns-btn" data-testid="bot-open-session" onClick={onOpenSession}>{t.bots.openSession}</button>
      </header>
      <div className="sa-scroll">
        <div className="bot-page-body">
          <p className="bot-note">{t.bots.nextSessionNote}</p>
          {error && <div className="scm-error" role="alert">{error}</div>}
          <section className="bot-sec">
            <div className="bot-sec-head"><h2 className="bot-sec-title">{t.bots.soul}</h2></div>
            <textarea
              className="ns-input bot-soul"
              value={soul}
              aria-label={t.bots.soul}
              placeholder={t.bots.soulPlaceholder}
              data-testid="bot-soul"
              onChange={(e) => setSoul(e.target.value)}
            />
            <div className="bot-actions">
              {dirty && <button type="button" className="ns-btn btn-ghost" onClick={() => setSoul(savedSoul)}>{t.bots.revert}</button>}
              <button
                type="button"
                className="ns-btn btn-primary"
                data-testid="bot-soul-save"
                aria-disabled={busy || !dirty || undefined}
                onClick={() => { if (dirty) void run(() => updateBot(id, bot.name, soul), true); }}
              >{busy && dirty ? t.bots.saving : t.bots.save}</button>
            </div>
          </section>
          <section className="bot-sec">
            <div className="bot-sec-head">
              <h2 className="bot-sec-title">{t.bots.memoryTitle}</h2>
              {detail.memory.length > 0 && <span className="bot-sec-count">{t.bots.memoryCount(detail.memory.length)}</span>}
            </div>
            {detail.memory.length === 0
              ? <p className="bot-empty">{t.bots.memoryEmpty}</p>
              : (
                <div className="bot-list" role="list" data-testid="bot-memory">
                  {memory.map((m, i) => (
                    <div key={`${i}:${m.line}`} role="listitem" className="bot-mem-row">
                      <time className="bot-mem-date">{memoryDate(m.date, t.locale)}</time>
                      <span className="bot-mem-text">{m.text}</span>
                      <button
                        type="button"
                        className="bot-icon-btn"
                        aria-label={t.bots.forget}
                        data-tip={t.bots.forgetShort}
                        data-testid="bot-forget"
                        onClick={() => void run(() => forgetBotMemory(id, m.line))}
                      ><Icon glyph={icTrash} size={14} /></button>
                    </div>
                  ))}
                </div>
              )}
            {!showAll && detail.memory.length > MEMORY_PREVIEW && (
              <button type="button" className="bot-more" onClick={() => setShowAll(true)}>{t.bots.showAll(detail.memory.length)}</button>
            )}
          </section>
          <section className="bot-sec">
            <div className="bot-sec-head"><h2 className="bot-sec-title">{t.bots.changesTitle}</h2></div>
            {detail.changes.length === 0
              ? <p className="bot-empty">{t.bots.changesEmpty}</p>
              : (
                <div className="bot-list" role="list" data-testid="bot-changes">
                  {detail.changes.map((c) => (
                    <div key={c.id} role="listitem" className="bot-chg-row">
                      <Icon glyph={CHANGE_ICON[c.kind]} size={14} className="bot-chg-icon" />
                      <div className="bot-chg-body">
                        <div className="bot-chg-title"><span>{changeTitle(t, c)}</span><time>{fmtAgo(Number(c.at), t)}</time></div>
                        {c.added.map((l, i) => <div key={"a" + i} className="bot-chg-line is-add">{l}</div>)}
                        {c.removed.map((l, i) => <div key={"r" + i} className="bot-chg-line is-del">{l}</div>)}
                      </div>
                      <button
                        type="button"
                        className="ns-btn btn-ghost is-sm"
                        data-testid="bot-undo"
                        onClick={() => void run(() => undoBotChange(id, c.id), c.file === "SOUL.md")}
                      >{t.bots.undo}</button>
                    </div>
                  ))}
                </div>
              )}
          </section>
        </div>
      </div>
    </div>
  );
}

export default BotPage;
