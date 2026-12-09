/// 「回到最新」未读数与新消息分隔线共用的计数口径（不认具体条目类型：终端会话的 ChatItem、对话会话的日志条目各给一个 kind）。
///
/// 按「回复」数，不按条目数：用户的一句话、一张报错卡各算 1；Agent 连着说的几段正文（中间夹工具调用、思考）合算 1。
/// 回合结束自动折叠后屏幕上只剩一段回答，按段数会让徽章显示 6、往下看只有 1 条（用户 12-09 反馈数字不准）。

/** 一条时间线条目算哪种未读；null = 不是人能认出来的一条消息（工具、思考、流式碎片、结构标记）。 */
export type UnseenKind = "user" | "agent" | "error";

export type UnseenView<T> = {
  items: readonly T[];
  idOf: (item: T) => string;
  kind: (item: T) => UnseenKind | null;
};

/** 从 start 起数有几条回复。起点落在一段回复中间时，剩下那截也算 1（有新内容可看）。 */
export function countUnseen<T>(items: readonly T[], kind: (item: T) => UnseenKind | null, start = 0): number {
  let count = 0;
  let previous: UnseenKind | null = null;
  for (let index = Math.max(0, start); index < items.length; index += 1) {
    const current = kind(items[index]);
    if (current === null) continue;
    if (current !== "agent" || previous !== "agent") count += 1;
    previous = current;
  }
  return count;
}

/** 脱离底部时读到哪：id = 那一刻看到的最后一条（inclusive 时从这条本身算起，用于停在新消息分隔线上）。
 *  这条后来不在时间线里了（乐观回显换成真消息、清空过上下文），退回按总数差值算：fallback = 当时的回复总数。 */
export type UnseenAnchor = { id: string | null; inclusive: boolean; fallback: number };

export function anchorAtEnd<T>(view: UnseenView<T>): UnseenAnchor {
  const last = view.items[view.items.length - 1];
  return { id: last === undefined ? null : view.idOf(last), inclusive: false, fallback: countUnseen(view.items, view.kind) };
}

/** 从 id 这条本身数起（停到新消息分隔线时用）。 */
export function anchorFrom<T>(view: UnseenView<T>, id: string): UnseenAnchor {
  const at = view.items.findIndex((item) => view.idOf(item) === id);
  const total = countUnseen(view.items, view.kind);
  return { id, inclusive: true, fallback: at < 0 ? total : total - countUnseen(view.items, view.kind, at) };
}

/** 锚点之后的回复数。按位置数而不是按总数差：前插的「更早历史」、接续会话的前序段都在锚点之前，天然不算。 */
export function unseenSince<T>(view: UnseenView<T>, anchor: UnseenAnchor): number {
  const at = anchor.id === null ? -1 : view.items.findIndex((item) => view.idOf(item) === anchor.id);
  if (at < 0) return Math.max(0, countUnseen(view.items, view.kind) - anchor.fallback);
  return countUnseen(view.items, view.kind, anchor.inclusive ? at : at + 1);
}
