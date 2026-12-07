// 时间线的渲染序列：真实 transcript + 乐观回显（displayItems），前面再接上接续会话的前序段（timelineItems）。
// 在 ChatWindow 原来前序段那段代码的位置调用（前序段的拉取 effect 就在这里注册）。
import { useEffect, useMemo, useRef } from "react";
import { getChatHistory, getSessionLineage, type AgentDescriptor, type ChatHistory, type ChatItem } from "../../api";
import { isHandoffInjectedPrompt } from "../../views/chat/historyMeta";
import { echoItemId, type OutgoingPrompt } from "../../views/chat/outgoingPrompts";
import { useSessionState, type SessionScope } from "../../views/chat/sessionScope";
import { countsAsUnseen } from "../../views/chat/useStickToBottom";

type PrefixSegment = { provider: string; items: ChatItem[]; cleared: boolean };

export function useTimelineItems({ scope, sessionId, history, items, pendingEchoes, agentsForOptions, provider, onOlderItems }: {
  scope: SessionScope;
  sessionId: number;
  history: ChatHistory | null;
  /** 当前会话的真实消息（useSessionTimeline 的 items）。 */
  items: ChatItem[];
  /** 还没落进 transcript 的乐观回显。 */
  pendingEchoes: readonly OutgoingPrompt[];
  agentsForOptions: AgentDescriptor[] | null;
  provider: string | null | undefined;
  /** 前插了这么多条旧消息（按 countsAsUnseen 计）：未读快照要同步抬高。异步回来时才调，调用方可以引用后面才声明的滚动 ref。 */
  onOlderItems: (added: number) => void;
}) {
  const onOlderItemsRef = useRef(onOlderItems);
  onOlderItemsRef.current = onOlderItems;
  // 渲染序列 = 真实 transcript + 乐观回显（以 user_text 形态挂在末尾）。
  // 消解/计数等逻辑一律读真实 items，回显只进显示层。交接注入语同样只在显示层处理：
  // 早先「切换引擎」串成接续链的会话，前序段已内联、分隔条说过来历，直接滤掉；复制出来的
  // 独立会话没有前序段，换成一句来历说明，否则开头凭空少一截、看不出上下文从哪来。
  const copiedSession = history?.predecessorId == null;
  const displayItems = useMemo<ChatItem[]>(() => {
    const visible = items.flatMap((item): ChatItem[] => {
      if (item.type !== "user_text" || !isHandoffInjectedPrompt(item.text)) return [item];
      return copiedSession ? [{ type: "meta", id: item.id, timestamp: item.timestamp, kind: "handoff-copied" }] : [];
    });
    if (pendingEchoes.length === 0) return visible;
    return [
      ...visible,
      ...pendingEchoes.map((echo) => ({
        type: "user_text" as const,
        id: echoItemId(echo.id),
        timestamp: null,
        text: echo.text,
      })),
    ];
  }, [items, pendingEchoes, copiedSession]);
  // ── 接续会话的前序段历史（跨 provider 切换的连续性）──
  // 切换引擎后新会话的时间线不从空白开始：前序段（已结束、内容静态）的完整消息内联在
  // 上方，段间以「切换至 X」分隔条衔接（见 timelineItems）。内容不变，进会话只取一次。换会话归零。
  const [prefixSegments, setPrefixSegments] = useSessionState<PrefixSegment[]>(scope, () => []);
  useEffect(() => {
    if (sessionId <= 0 || history?.predecessorId == null || prefixSegments.length > 0) return;
    let cancelled = false;
    (async () => {
      try {
        const chain = await getSessionLineage(sessionId);
        const predecessors = chain.filter((entry) => entry.id !== sessionId);
        const segments: PrefixSegment[] = [];
        for (const entry of predecessors) {
          const full = await getChatHistory(entry.id, 0, true).catch(() => null);
          if (cancelled) return;
          segments.push({
            provider: entry.provider,
            items: full && full.supported !== false ? full.items.filter((item) => item.type !== "prompt_queued") : [],
            cleared: full?.clearedContext ?? false,
          });
        }
        if (!cancelled) {
          // 前序段是旧历史（同 loadEarlier 的前插）：未读快照同步抬高，否则接续段
          // 在脱离底部期间到达时，整段旧消息会被差值算成未读。
          onOlderItemsRef.current(segments.reduce((n, segment) => n + segment.items.filter(countsAsUnseen).length, 0));
          setPrefixSegments(segments);
        }
      } catch {
        // 链读取失败：prefixSegments 保持空，时间线退回 handoffContinued 注脚。
      }
    })();
    return () => { cancelled = true; };
  // eslint-disable-next-line react-hooks/exhaustive-deps -- setPrefixSegments 是 useState setter，引用稳定
  }, [sessionId, history?.predecessorId, prefixSegments.length]);
  // 渲染序列 = 前序段（含段间与当前段的分隔条）+ 当前会话消息。分隔条的展示名在渲染期
  // 解析（agentsForOptions 可能晚于拉取到达），拿不到就退回 provider id。`/clear` 接出来的那一段
  // 前面写「已清空上下文」，不写「完整上下文已交接」（那一段确实没带上下文）。
  const timelineItems = useMemo<ChatItem[]>(() => {
    const filled = prefixSegments.filter((segment) => segment.items.length > 0);
    if (filled.length === 0) return displayItems;
    const nameOf = (id: string) => agentsForOptions?.find((agent) => agent.id === id)?.display_name ?? id;
    const out: ChatItem[] = [];
    const divider = (id: string, cleared: boolean, to: string): ChatItem =>
      ({ type: "meta", id, timestamp: null, kind: cleared ? "context-cleared" : `handoff:${nameOf(to)}` });
    filled.forEach((segment, index) => {
      if (index > 0) out.push(divider(`handoff-${index}`, segment.cleared, segment.provider));
      out.push(...segment.items);
    });
    out.push(divider("handoff-current", history?.clearedContext ?? false, provider ?? ""));
    return [...out, ...displayItems];
  }, [prefixSegments, displayItems, agentsForOptions, provider, history?.clearedContext]);
  // 前序内容没取到（或本来就没有）时的来历注脚；取到后由分隔条接力表达同一事实。
  const showHandoffNote = history?.predecessorId != null && prefixSegments.every((segment) => segment.items.length === 0);
  return { displayItems, prefixSegments, timelineItems, showHandoffNote };
}
