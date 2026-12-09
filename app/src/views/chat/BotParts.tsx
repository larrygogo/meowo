// bot 第一期（任务 20261209-meowo-bots）：侧栏「Bot」一节、新建弹窗、头像。设置页在 BotPage.tsx（懒加载）。
//
// 侧栏的约定（用户：不另起待处理队列）：bot 一行一个、顺序固定（先建的在前），不计数、不重排、不自动跳；
// 只有要你出手（等待输入、待授权、出错）时行尾写状态词，运行中只亮头像角上的点，空闲什么都不挂。
import { useEffect, useState, type CSSProperties } from "react";
import { Icon } from "../../icons/Icon";
import { icPlus, icSettings } from "../../icons/glyphs";
import { useT } from "../../i18n";
import { liveSessionTone, newSession, type LiveSession, type SessionTone } from "../../api";
import { sessionRowLabel, sessionStatusLabel } from "../../i18n/statusVocab";
import { formatBackendError } from "../../i18n/errors";
import { agentAssets, tintStyle } from "../../providers";
import { useAgents } from "../../useAgents";
import { AppModal } from "../AppModal";
import {
  botAgents, botHue, botOf, botSession, closeNewBot, createBot, openBotPage, openNewBot, useBots,
  useNewBotOpen, type Bot,
} from "../../bots";

export function BotAvatar({ bot, size = "sm", tone, approval }: { bot: Pick<Bot, "id" | "name">; size?: "sm" | "md"; tone?: SessionTone | null; approval?: boolean }) {
  const t = useT();
  const showDot = approval || tone === "running" || tone === "background" || tone === "pending" || tone === "waiting" || tone === "error";
  return (
    <span className={"bot-av is-" + size} style={{ ["--bot-h" as string]: String(botHue(bot.id)) } as CSSProperties} aria-hidden={showDot ? undefined : "true"}>
      <span aria-hidden="true">{Array.from(bot.name)[0] ?? "?"}</span>
      {showDot && (approval
        ? <i className="chat-sidebar-dot is-approval" role="img" aria-label={t.vocab.request.approval} />
        : <i className={"chat-sidebar-dot is-" + tone} role="img" aria-label={sessionStatusLabel(t, tone!)} />)}
    </span>
  );
}

/** 一个 bot 对应的会话行：已加载的列表里、家目录是它的，取最近活动的那条（列表本就按活跃排序，取第一条）。 */
function sessionOf(bot: Bot, items: readonly LiveSession[]): LiveSession | null {
  return items.find((item) => botOf(item.cwd)?.id === bot.id) ?? null;
}

/** 打开 bot 的长期会话：已在列表里就选中；否则问后端最近一条（可能在「已完成」里）；都没有就新建。 */
export async function openBotSession(bot: Bot, items: readonly LiveSession[], onSelect: (id: number) => void): Promise<void> {
  const loaded = sessionOf(bot, items);
  if (loaded) { onSelect(loaded.session.id); return; }
  const sid = await botSession(bot.id);
  if (sid != null) { onSelect(sid); return; }
  // 桌面上新建会话由后端开窗即导航到新会话，这里不用拿 id。
  await newSession(bot.home, bot.agent);
}

export function BotSidebarSection({ items, activeId, approvalAwaitingIds, onSelect, onError }: {
  /** 已加载列表里属于 bot 的会话（侧栏已把它们从「会话」节里拿走）。 */
  items: readonly LiveSession[];
  activeId: number;
  approvalAwaitingIds: ReadonlySet<number>;
  onSelect: (id: number) => void;
  onError: (message: string) => void;
}) {
  const t = useT();
  const bots = useBots();
  const [opening, setOpening] = useState<string | null>(null);
  const open = async (bot: Bot) => {
    if (opening) return;
    setOpening(bot.id);
    try {
      await openBotSession(bot, items, onSelect);
    } catch (e) {
      onError(`${t.bots.openFailed}：${formatBackendError(e, t.locale)}`);
    } finally {
      setOpening(null);
    }
  };
  return (
    <>
      <div className="chat-sidebar-list-section">
        <span className="chat-sidebar-section-label" role="heading" aria-level={3}>
          <span className="chat-sidebar-section-title">{t.bots.section}</span>
        </span>
        <button type="button" className="chat-sidebar-section-btn" aria-label={t.bots.newBot} data-tip={t.bots.newBot} data-testid="bot-new" onClick={openNewBot}>
          <Icon glyph={icPlus} size={14} />
        </button>
      </div>
      <div className="chat-sidebar-group bot-sidebar-group" data-testid="bot-section">
        {bots.map((bot) => {
          const item = sessionOf(bot, items);
          const tone = item ? liveSessionTone(item) : null;
          const approval = !!item && approvalAwaitingIds.has(item.session.id);
          const needsYou = approval || tone === "waiting" || tone === "pending" || tone === "error";
          const active = !!item && item.session.id === activeId;
          return (
            <div
              key={bot.id}
              role="button"
              tabIndex={-1}
              data-testid="bot-row"
              data-bot-id={bot.id}
              className={"chat-sidebar-item bot-sidebar-item" + (active ? " is-active" : "")}
              aria-current={active ? "true" : undefined}
              aria-busy={opening === bot.id || undefined}
              onClick={(event) => { if (!(event.target as HTMLElement).closest("button")) void open(bot); }}
              onKeyDown={(event) => { if (event.key === "Enter" && event.target === event.currentTarget) void open(bot); }}
            >
              <BotAvatar bot={bot} tone={tone} approval={approval} />
              <span className="chat-sidebar-text">
                <span className="chat-sidebar-name">
                  <span className="chat-sidebar-name-text" data-tip={t.bots.memoryTip(bot.memoryCount)}>
                    <span className="chat-sidebar-name-inner">{bot.name}</span>
                  </span>
                </span>
              </span>
              {needsYou && tone && <span className={"bot-sidebar-tail is-" + (approval ? "approval" : tone)}>{sessionRowLabel(t, tone, approval)}</span>}
              <button
                type="button"
                className="bot-sidebar-gear"
                aria-label={t.bots.settings(bot.name)}
                data-tip={t.bots.settings(bot.name)}
                data-testid="bot-settings"
                onClick={() => openBotPage(bot.id)}
              >
                <Icon glyph={icSettings} size={14} />
              </button>
            </div>
          );
        })}
      </div>
    </>
  );
}

/** 窗口里唯一的新建 bot 弹窗（侧栏「+」经 openNewBot 叫出）。 */
export function NewBotHost() {
  const open = useNewBotOpen();
  return open ? <NewBotModal /> : null;
}

function NewBotModal() {
  const t = useT();
  const agentNameOf = useAgents().name;
  const [supported, setSupported] = useState<string[] | null>(null);
  const [name, setName] = useState("");
  const [soul, setSoul] = useState("");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let alive = true;
    botAgents().then((ids) => { if (alive) setSupported(ids); }).catch(() => { if (alive) setSupported([]); });
    return () => { alive = false; };
  }, []);
  const agent = supported?.[0] ?? null;
  const ready = !!name.trim() && !!agent;
  const close = () => { if (!saving) closeNewBot(); };
  const save = async () => {
    if (saving || !ready || !agent) return;
    setSaving(true);
    setError(null);
    try {
      const bot = await createBot(name, soul, agent);
      closeNewBot();
      openBotPage(bot.id);
    } catch (e) {
      setError(formatBackendError(e, t.locale));
      setSaving(false);
    }
  };
  return (
    <AppModal label={t.bots.newTitle} className="ws-editor bot-new" onClose={close}>
      <div className="chat-modal-title">{t.bots.newTitle}</div>
      <label className="ns-field">
        <span className="ns-label">{t.bots.name}</span>
        <input
          className="ns-input"
          value={name}
          autoFocus
          maxLength={40}
          placeholder={t.bots.namePlaceholder}
          data-testid="bot-new-name"
          onChange={(e) => setName(e.target.value)}
          onKeyDown={(e) => { if (e.key === "Enter" && !e.nativeEvent.isComposing) { e.preventDefault(); void save(); } }}
        />
      </label>
      <label className="ns-field">
        <span className="ns-label">{t.bots.soul}<span className="bot-optional">{t.bots.optional}</span></span>
        <textarea
          className="ns-input bot-soul is-short"
          value={soul}
          placeholder={t.bots.soulPlaceholder}
          data-testid="bot-new-soul"
          onChange={(e) => setSoul(e.target.value)}
        />
      </label>
      <div className="ns-field">
        <span className="ns-label">{t.bots.agent}</span>
        {agent && <AgentLine id={agent} name={agentNameOf(agent)} tip={supported && supported.length === 1 ? t.bots.agentOnlyTip : undefined} />}
      </div>
      {error && <div className="scm-error" role="alert">{error}</div>}
      <div className="chat-modal-actions">
        <button type="button" className="ns-btn" aria-disabled={saving || undefined} onClick={close}>{t.newSession.cancel}</button>
        <button type="button" className="ns-btn btn-primary" data-testid="bot-new-create" aria-disabled={saving || !ready || undefined} onClick={() => void save()}>
          {saving ? t.bots.creating : t.bots.create}
        </button>
      </div>
    </AppModal>
  );
}

export function AgentLine({ id, name, tip }: { id: string; name: string; tip?: string }) {
  const { Icon: Mark } = agentAssets(id);
  return (
    <div className="bot-agent-line" data-tip={tip}>
      <span className="bot-agent-mark" style={tintStyle(id)}><Mark /></span>
      {name}
    </div>
  );
}

