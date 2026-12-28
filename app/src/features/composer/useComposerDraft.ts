import { useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent, type RefObject, type SetStateAction } from "react";
import type { ChatItem } from "../../api";
import type { useT } from "../../i18n";
import { useHistoryRecall } from "./promptKeys";
import { formatReviewComments, type ReviewComment } from "../../views/chat/diffComments";
import { loadStoredDrafts, saveStoredDraft, type Attachment } from "../../views/chat/drafts";
import { promptRecallText } from "../../views/chat/promptRecall";
import { joinComposerQuotes, normalizeQuote, splitComposerQuotes } from "../../views/chat/QuoteSelection";

type T = ReturnType<typeof useT>;

/** 一个会话的输入框草稿：正文 + 附件 + 光标选区。按会话存、切会话时换。 */
export type ComposerDraftValue = {
  prompt: string;
  attachments: Attachment[];
  selectionStart?: number;
  selectionEnd?: number;
};

export type ComposerDraftDeps = {
  sessionId: number;
  /** 当前会话的消息（↑ 召回只翻自己发过的 user_text）。 */
  items: readonly ChatItem[];
  /** agent 认 `@路径` 写法：面板「添加到对话」插 `@路径`，否则插裸路径。 */
  mention: boolean;
  t: T;
  /** 输入框本身（插入后聚焦、放光标；↑ 召回读光标所在行）。 */
  promptInputRef: RefObject<HTMLTextAreaElement>;
};

export type ComposerDraft = ReturnType<typeof useComposerDraft>;

/// 把光标放到 at 处并聚焦（下一帧：value 要等 setPrompt 渲染完才是新的）。
function focusAt(input: RefObject<HTMLTextAreaElement>, at: number, preventScroll = false) {
  requestAnimationFrame(() => {
    const el = input.current;
    if (!el) return;
    if (preventScroll) el.focus({ preventScroll: true });
    else el.focus();
    el.setSelectionRange(at, at);
  });
}

/**
 * 输入框草稿：正文与附件的状态、按会话的草稿表（localStorage 恢复与 400ms 防抖落盘）、
 * 往输入框里插东西的各种入口（「+」菜单的 `/` `@`、面板的「添加到对话」「交给 agent」、引用、
 * 审查评论、建议回复、检查卡的「让 AI 修」、欢迎面板的起手句）、↑ 召回自己发过的话。
 * 换会话由装配层的 resetTo 调 takeDraft / applyDraft 存取，这里不碰会话切换本身。
 */
export function useComposerDraft({ sessionId, items, mention, t, promptInputRef }: ComposerDraftDeps) {
  const [prompt, setPrompt] = useState("");
  const [attachments, setAttachments] = useState<Attachment[]>([]);
  const promptRef = useRef(prompt);
  const attachmentsRef = useRef(attachments);
  // 引用小框（照微信的引用回复，在输入框上方、带 ×）：输入框里只有自己写的话，引用单独存。
  // 对外（发送、排队、草稿落盘、换会话）一律用 outgoing：引用块拼在正文前面的原文，
  // 发送链路和草稿格式都不用认识「引用」；原文装回来（撤回、放回输入框、恢复草稿）时经 absorb 再拆开。
  const [quotes, setQuotes] = useState<string[]>([]);
  const outgoing = useMemo(() => joinComposerQuotes(quotes, prompt), [quotes, prompt]);
  const outgoingRef = useRef(outgoing);
  outgoingRef.current = outgoing;
  const absorb = useCallback((text: string) => {
    const parts = splitComposerQuotes(text);
    setQuotes(parts.quotes);
    setPrompt(parts.own);
  }, []);
  /// 发送链路用的 setPrompt：读写的都是拼好的原文（清空 = 正文和引用一起清）。
  const setOutgoing = useCallback((next: SetStateAction<string>) => {
    absorb(typeof next === "function" ? next(outgoingRef.current) : next);
  }, [absorb]);
  const removeQuote = useCallback((index: number) => {
    setQuotes((current) => current.filter((_, at) => at !== index));
  }, []);
  // 惰性初始化:从 localStorage 灌入历史草稿(useRef 的参数每次渲染都会求值,不能直接放)。
  const [initialDrafts] = useState(loadStoredDrafts);
  const draftsRef = useRef(initialDrafts);
  // 挂载恢复当前会话草稿(resetTo 只覆盖切换路径,首开窗口这条要单独走)。
  useEffect(() => {
    const draft = draftsRef.current.get(sessionId);
    if (draft && (draft.prompt || draft.attachments.length > 0)) {
      absorb(draft.prompt);
      setAttachments(draft.attachments);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- 仅首帧恢复一次
  }, []);
  // 草稿落盘:400ms 防抖合并连续击键;空草稿删条目(发送成功清空输入框即自动清理)。
  // 每会话一个 key,只写/删自己这条——多窗并存互不覆盖,无读-改-写竞态。
  const pendingSave = useRef<(() => void) | null>(null);
  useEffect(() => {
    const flush = () => pendingSave.current?.();
    window.addEventListener("pagehide", flush);
    return () => {
      window.removeEventListener("pagehide", flush);
      flush();
    };
  }, [sessionId]);
  useEffect(() => {
    if (sessionId <= 0) return;
    const save = () => {
      pendingSave.current = null;
      saveStoredDraft(sessionId, outgoing, attachments);
    };
    pendingSave.current = save;
    const timer = window.setTimeout(save, 400);
    return () => window.clearTimeout(timer);
  }, [sessionId, outgoing, attachments]);
  // submitToTerminal 回车前复核用的实时镜像:闭包里读 state 会拿到过期值。
  promptRef.current = prompt;
  attachmentsRef.current = attachments;

  // ↑ 取回历史消息(CLI 惯例):空输入框按 ↑ 进入浏览,↑/↓ 前后翻,翻回最新即回到空框;
  // 一旦手动编辑退出浏览态(当前文本保留成草稿)。只浏览自己发过的 user_text。
  const userHistory = useMemo(
    // 召回规则与对话会话共用（chat/promptRecall）。
    () => items
      .flatMap((item) => (item.type === "user_text" ? [promptRecallText(item.text)] : []))
      .filter((text) => text.length > 0),
    [items],
  );
  const { recallKey, leaveRecall } = useHistoryRecall({ history: userHistory, idle: !outgoing.trim(), apply: absorb, inputRef: promptInputRef });
  useEffect(() => { leaveRecall(); }, [sessionId, leaveRecall]);

  /// 换会话时取出要换上的草稿。claim=true：临时负 id 被认领成真 id——同一个 PTY 只是换了编号，
  /// 输入框的字和已粘的图原样跟过去，旧编号那条删掉；否则把当前草稿存进旧会话名下，取出新会话的。
  const takeDraft = useCallback((from: number, to: number, claim: boolean): ComposerDraftValue | undefined => {
    const input = promptInputRef.current;
    const selection = input && typeof input.selectionStart === "number" && typeof input.selectionEnd === "number"
      ? { selectionStart: input.selectionStart, selectionEnd: input.selectionEnd }
      : {};
    if (claim) {
      const draft: ComposerDraftValue = { prompt: outgoingRef.current, attachments: attachmentsRef.current, ...selection };
      draftsRef.current.delete(from);
      return draft;
    }
    draftsRef.current.set(from, {
      prompt: outgoingRef.current,
      attachments: attachmentsRef.current,
      ...selection,
    });
    return draftsRef.current.get(to);
  }, [promptInputRef]);
  /// 换上取出的草稿（没有就清空），↑ 召回的浏览态一并作废。
  const applyDraft = useCallback((draft: ComposerDraftValue | undefined) => {
    absorb(draft?.prompt ?? "");
    setAttachments(draft?.attachments ?? []);
    leaveRecall();
    if (draft?.selectionStart != null || draft?.selectionEnd != null) {
      const start = draft.selectionStart ?? draft.selectionEnd ?? 0;
      const end = draft.selectionEnd ?? start;
      requestAnimationFrame(() => {
        const el = promptInputRef.current;
        if (!el) return;
        const max = el.value.length;
        el.setSelectionRange(Math.max(0, Math.min(start, max)), Math.max(0, Math.min(end, max)));
      });
    }
  }, [absorb, leaveRecall, promptInputRef]);
  /// 往某个会话的草稿表里改正文（终端输入框里的原稿搬进对话页时用，见 chat/nativeDraft）。
  const mergeStoredPrompt = useCallback((sid: number, merge: (prompt: string) => string) => {
    const stored = draftsRef.current.get(sid);
    draftsRef.current.set(sid, { prompt: merge(stored?.prompt ?? ""), attachments: stored?.attachments ?? [] });
  }, []);

  // 评论拼成文字接在已打的字后面,光标放到末尾:用户可能还想补一句总的要求再发。
  const insertReviewComments = (comments: { list: readonly ReviewComment[]; clear: () => void }, mainDir: string | null) => {
    const block = formatReviewComments(comments.list, mainDir, {
      intro: t.chat.reviewCommentsIntro,
      removedLine: t.chat.reviewCommentsRemovedLine,
    });
    const current = promptRef.current.trimEnd();
    const text = current ? `${current}\n\n${block}` : block;
    setPrompt(text);
    comments.clear();
    focusAt(promptInputRef, text.length);
  };
  /// 「+」菜单把触发符放进输入框：「/」只在开头生效（slashMatchesFor），且只在空输入框时给；
  /// 「@」插在光标处，前面不是空白时补一个空格（@ 补全要求 token 前是空白或行首）。
  const insertIntoPrompt = (token: string, atStart = false) => {
    const current = promptRef.current;
    const input = promptInputRef.current;
    const caret = atStart ? 0 : (input?.selectionStart ?? current.length);
    const before = current.slice(0, caret);
    const insert = !atStart && before && !/\s$/.test(before) ? ` ${token}` : token;
    const next = before + insert + current.slice(caret);
    const at = before.length + insert.length;
    setPrompt(next);
    focusAt(promptInputRef, at);
  };
  // 面板路径菜单的「添加到对话」：认 @ 补全的 agent 插 `@路径`，其余插裸路径（agent 一样读得懂）。
  // SidePanel 是 memo 的，经 ref 拿最新的 insertIntoPrompt，回调本身保持稳定。
  const insertIntoPromptRef = useRef(insertIntoPrompt);
  insertIntoPromptRef.current = insertIntoPrompt;
  const mentionPrefix = mention ? "@" : "";
  const mentionPath = useCallback((rel: string) => insertIntoPromptRef.current(`${mentionPrefix}${rel} `), [mentionPrefix]);
  // 选中 AI 回复里的一段点「引用」：加一个引用小框（可以连引几段），光标停在正文末尾接着写。
  // 聚焦不带滚动：对话区停在原来读到的位置（QuoteSelection.tsx）。
  const quoteIntoPrompt = useCallback((text: string) => {
    const quote = normalizeQuote(text);
    if (!quote) return;
    setQuotes((current) => [...current, quote]);
    focusAt(promptInputRef, promptRef.current.length, true);
  }, [promptInputRef]);
  // 建议回复：填进输入框、光标放到末尾接着改，不发。
  const acceptSuggestion = (text: string) => {
    setPrompt(text);
    focusAt(promptInputRef, text.length, true);
  };
  // 检查卡的「让 AI 重跑 / 修」：输入框空着就整句放进去；已经有这句就不再重复；有别的草稿就接在后面另起一段。
  const fillPromptText = useCallback((text: string) => {
    const current = promptRef.current;
    const next = current.includes(text) ? current : current.trim() ? `${current.replace(/\s+$/, "")}\n\n${text}` : text;
    setPrompt(next);
    focusAt(promptInputRef, next.length, true);
  }, [promptInputRef]);
  // 「更改」面板的「交给 agent」（冲突、拉取冲突）：把现成的一句话放进输入框，用户看过再发。
  const insertPanelPrompt = useCallback((text: string) => insertIntoPromptRef.current(text), []);
  const pickStarter = (text: string) => {
    setPrompt(text);
    // 预填后光标放到末尾:斜杠命令接着打参数,@ 接着触发文件补全。
    focusAt(promptInputRef, text.length);
  };
  /// 对话会话页发出去了：只清掉本次提交的快照，不吞掉用户后来输入的新内容。
  const clearSent = (sent: ComposerDraftValue) => {
    if (outgoingRef.current === sent.prompt) { setPrompt(""); setQuotes([]); }
    setAttachments((current) => current.filter((file) => !sent.attachments.some((done) => done.path === file.path)));
  };
  /// 排队卡片的「放回输入框」：原文放在已有草稿前面，附件去重后排在前面。
  const restoreDraft = (text: string, files: Attachment[]) => {
    setOutgoing((current) => (current.trim() && text ? `${text}\n\n${current}` : current || text));
    setAttachments((current) => [...files.filter((file) => !current.some((kept) => kept.path === file.path)), ...current]);
  };


  const restoreFailedPrompt = (sid: number, message: string, files: Attachment[]) => {
    const stored = draftsRef.current.get(sid);
    const prompt = [message, stored?.prompt].filter(Boolean).join("\n\n");
    const attachments = [...files, ...(stored?.attachments ?? []).filter((file) => !files.some((sent) => sent.path === file.path))];
    draftsRef.current.set(sid, { prompt, attachments });
    saveStoredDraft(sid, prompt, attachments);
  };

  return {
    prompt, setPrompt, promptRef,
    restoreFailedPrompt,
    quotes, removeQuote, outgoing, outgoingRef, setOutgoing,
    attachments, setAttachments, attachmentsRef,
    promptInputRef,
    takeDraft, applyDraft, mergeStoredPrompt,
    saveBeforeSwitch: () => saveStoredDraft(sessionId, outgoingRef.current, attachmentsRef.current),
    insertIntoPrompt, mentionPath, quoteIntoPrompt, insertReviewComments, insertPanelPrompt,
    acceptSuggestion, fillPromptText, pickStarter, clearSent, restoreDraft,
    recallKey, leaveRecall,
  };
}

/**
 * 输入框随内容长高与展开编辑（对照 Kimi「展开输入框进行多行编辑」）。两个 effect 原样搬自
 * ChatWindow，单独成 hook 是为了在装配层原来的位置调用，effect 先后不变。
 */
export function useComposerHeight({ prompt, view, promptInputRef }: {
  prompt: string;
  /** 视图切回对话页时重算一次高度（隐藏时 scrollHeight 为 0）。 */
  view: string;
  promptInputRef: RefObject<HTMLTextAreaElement>;
}) {
  // 输入框随内容长高（上限与 CSS max-height:150px 对齐）：rows=1 + min-height 曾把高度
  // 钉死不动，max-height 是死代码——写 5 行提示词只能在 3 行可视高的框里内部滚动。
  // 依赖 prompt 而非 onChange：清空发送、恢复草稿等程序化赋值也要跟着缩/涨。
  // 展开编辑：长提示词在 150px 的框里只能内部滚着改，展开后编辑区拉高到约半屏。
  // 内容写长了才给展开钮；清空（发送后）自动收回。
  const [composerExpanded, setComposerExpanded] = useState(false);
  const promptLong = prompt.split("\n").length >= 4 || prompt.length > 300;
  useEffect(() => { if (!prompt) setComposerExpanded(false); }, [prompt]);
  useEffect(() => {
    const el = promptInputRef.current;
    if (!el) return;
    el.style.height = "auto";
    const cap = composerExpanded ? Math.min(Math.round(window.innerHeight * 0.55), 560) : 150;
    // 展开态直接给满高度，空行少时也是一块完整的编辑区，不是只长一点点。
    el.style.height = `${composerExpanded ? cap : Math.min(el.scrollHeight, cap)}px`;
  // promptInputRef 是装配层传进来的稳定 ref，进依赖只为满足 exhaustive-deps，不会多触发。
  }, [prompt, view, composerExpanded, promptInputRef]);
  return { composerExpanded, setComposerExpanded, promptLong };
}
