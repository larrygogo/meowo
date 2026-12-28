// 输入框草稿（useComposerDraft / useComposerHeight）：挂载恢复、400ms 防抖落盘、各种插入入口、
// 切会话时的存取（换会话 / 认领）、↑ 召回、展开高度。
import { act, cleanup, renderHook } from "@testing-library/react";
import type { KeyboardEvent } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ChatItem } from "../../api";
import { zh } from "../../i18n/zh";
import { saveStoredDraft } from "../../views/chat/drafts";
import { useComposerDraft, useComposerHeight, type ComposerDraftDeps } from "./useComposerDraft";

const DRAFT_KEY = (id: number) => `meowo-chat-draft:${id}`;
const stored = (id: number) => {
  const raw = localStorage.getItem(DRAFT_KEY(id));
  return raw ? (JSON.parse(raw) as { prompt: string; attachments: unknown[] }) : null;
};
const file = (path: string) => ({ path, name: path.split("/").pop()!, image: path.endsWith(".png") });
const userText = (id: string, text: string): ChatItem => ({ type: "user_text", id, timestamp: null, text } as ChatItem);

function setup(overrides: Partial<ComposerDraftDeps> = {}) {
  // 真 textarea：插入函数要读光标、设选区、聚焦。
  const input = document.createElement("textarea");
  document.body.appendChild(input);
  const deps: ComposerDraftDeps = { sessionId: 7, items: [], mention: false, t: zh, promptInputRef: { current: input }, ...overrides };
  const hook = renderHook((props: ComposerDraftDeps) => useComposerDraft(props), { initialProps: deps });
  return { ...hook, input, deps };
}

/** 跑掉插入函数里排的那一帧（聚焦、放光标）。 */
const flushFrame = () => act(() => new Promise<void>((resolve) => requestAnimationFrame(() => resolve())));

const key = (input: HTMLTextAreaElement, name: string) => {
  const preventDefault = vi.fn();
  return { event: { key: name, keyCode: 0, currentTarget: input, preventDefault } as unknown as KeyboardEvent<HTMLTextAreaElement>, preventDefault };
};

beforeEach(() => localStorage.clear());
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  document.body.innerHTML = "";
});

describe("恢复与落盘", () => {
  it("挂载时恢复当前会话的草稿（正文与附件）", () => {
    saveStoredDraft(7, "写到一半", [file("C:/a/b.png")]);
    const { result } = setup();
    expect(result.current.prompt).toBe("写到一半");
    expect(result.current.attachments.map((item) => item.path)).toEqual(["C:/a/b.png"]);
    expect(result.current.promptRef.current).toBe("写到一半");
    expect(result.current.attachmentsRef.current).toHaveLength(1);
  });

  it("只在挂载时恢复一次：之后换 sessionId 不会自己去读草稿表", () => {
    saveStoredDraft(8, "别的会话", []);
    const { result, rerender, deps } = setup();
    rerender({ ...deps, sessionId: 8 });
    expect(result.current.prompt).toBe("");
  });

  it("400ms 防抖落盘，连续击键只写最后一次；空草稿删条目", () => {
    vi.useFakeTimers();
    const { result } = setup();
    act(() => result.current.setPrompt("a"));
    act(() => { vi.advanceTimersByTime(300); });
    act(() => result.current.setPrompt("ab"));
    act(() => { vi.advanceTimersByTime(399); });
    expect(stored(7)).toBeNull();
    act(() => { vi.advanceTimersByTime(1); });
    expect(stored(7)?.prompt).toBe("ab");
    act(() => result.current.setPrompt(""));
    act(() => { vi.advanceTimersByTime(400); });
    expect(stored(7)).toBeNull();
  });

  it("临时 id（负数）与 0 不落盘", () => {
    vi.useFakeTimers();
    const { result } = setup({ sessionId: -3 });
    act(() => result.current.setPrompt("临时"));
    act(() => { vi.advanceTimersByTime(1000); });
    expect(stored(-3)).toBeNull();
  });
});

describe("切会话的存取", () => {
  it("换会话：当前草稿存进旧会话名下，取出新会话的，换上后召回浏览态作废", () => {
    const { result } = setup({ items: [userText("u1", "上一句")] });
    act(() => {
      result.current.setPrompt("A 的草稿");
      result.current.setAttachments([file("C:/x.txt")]);
    });
    let draft = result.current.takeDraft(7, 8, false);
    expect(draft).toBeUndefined();
    act(() => result.current.applyDraft(draft));
    expect(result.current.prompt).toBe("");
    expect(result.current.attachments).toEqual([]);
    // 回到 7：拿回刚才存的。
    draft = result.current.takeDraft(8, 7, false);
    expect(draft).toEqual({ prompt: "A 的草稿", attachments: [file("C:/x.txt")], selectionStart: 0, selectionEnd: 0 });
    act(() => result.current.applyDraft(draft));
    expect(result.current.prompt).toBe("A 的草稿");
    expect(result.current.attachments).toEqual([file("C:/x.txt")]);
  });

  it("认领（临时 id → 真 id）：草稿原样跟过去，旧编号那条删掉", () => {
    const { result } = setup({ sessionId: -2 });
    act(() => result.current.setPrompt("新会话第一句"));
    const draft = result.current.takeDraft(-2, 40, true);
    expect(draft).toEqual({ prompt: "新会话第一句", attachments: [], selectionStart: 0, selectionEnd: 0 });
    // 旧编号没有留下草稿：再切回 -2 取到的是空。
    expect(result.current.takeDraft(40, -2, false)).toBeUndefined();
  });

  it("mergeStoredPrompt 改的是草稿表里那个会话的正文，附件保留", () => {
    const { result } = setup();
    act(() => result.current.setAttachments([file("C:/k.png")]));
    result.current.takeDraft(7, 8, false);
    result.current.mergeStoredPrompt(7, (prev) => `${prev}终端里的原稿`);
    expect(result.current.takeDraft(8, 7, false)).toEqual({ prompt: "终端里的原稿", attachments: [file("C:/k.png")] });
  });
});

describe("插入入口", () => {
  it("「+」菜单：@ 插在光标处、前面不是空白补空格；/ 放在开头", async () => {
    const { result, input } = setup();
    act(() => result.current.setPrompt("看看这个"));
    input.value = "看看这个";
    input.setSelectionRange(2, 2);
    act(() => result.current.insertIntoPrompt("@"));
    expect(result.current.prompt).toBe("看看 @这个");
    await flushFrame();
    expect(document.activeElement).toBe(input);
    expect(input.selectionStart).toBe(4);
    act(() => result.current.setPrompt(""));
    input.value = "";
    act(() => result.current.insertIntoPrompt("/", true));
    expect(result.current.prompt).toBe("/");
  });

  it("面板「添加到对话」：认 @ 的 agent 插 @路径，否则插裸路径；回调引用稳定", () => {
    const { result, rerender, deps } = setup({ mention: true });
    const first = result.current.mentionPath;
    act(() => result.current.mentionPath("src/a.ts"));
    expect(result.current.prompt).toBe("@src/a.ts ");
    rerender({ ...deps, mention: true, items: [] });
    expect(result.current.mentionPath).toBe(first);
    rerender({ ...deps, mention: false });
    act(() => result.current.setPrompt(""));
    act(() => result.current.mentionPath("b.ts"));
    expect(result.current.prompt).toBe("b.ts ");
  });

  it("引用进输入框上方的小框，正文不动、光标放到正文末尾；发出去的原文引用块在前", async () => {
    const { result, input } = setup();
    act(() => result.current.setPrompt("我的问题"));
    act(() => result.current.quoteIntoPrompt("一段回复"));
    act(() => result.current.quoteIntoPrompt("  另一段\r\n\n\n\n第二行  "));
    expect(result.current.prompt).toBe("我的问题");
    expect(result.current.quotes).toEqual(["一段回复", "另一段\n\n第二行"]);
    expect(result.current.outgoing).toBe("> 一段回复\n\n> 另一段\n>\n> 第二行\n\n我的问题");
    input.value = result.current.prompt;
    await flushFrame();
    expect(input.selectionStart).toBe(result.current.prompt.length);
    act(() => result.current.removeQuote(0));
    expect(result.current.quotes).toEqual(["另一段\n\n第二行"]);
  });

  it("发送链路按原文读写：清空连引用一起清，放回带引用的原文时引用回到小框", () => {
    const { result } = setup();
    act(() => result.current.setPrompt("问题"));
    act(() => result.current.quoteIntoPrompt("引的话"));
    const sent = { prompt: result.current.outgoing, attachments: [] };
    act(() => result.current.clearSent(sent));
    expect(result.current.prompt).toBe("");
    expect(result.current.quotes).toEqual([]);
    act(() => result.current.setPrompt("新写的"));
    act(() => result.current.restoreDraft(sent.prompt, []));
    expect(result.current.quotes).toEqual(["引的话"]);
    expect(result.current.prompt).toBe("问题\n\n新写的");
  });

  it("检查卡「让 AI 修」：空框放整句、已有这句不重复、有别的草稿另起一段", () => {
    const { result } = setup();
    act(() => result.current.fillPromptText("修一下测试"));
    expect(result.current.prompt).toBe("修一下测试");
    act(() => result.current.fillPromptText("修一下测试"));
    expect(result.current.prompt).toBe("修一下测试");
    act(() => result.current.setPrompt("先看看  "));
    act(() => result.current.fillPromptText("修一下测试"));
    expect(result.current.prompt).toBe("先看看\n\n修一下测试");
  });

  it("审查评论拼成文字接在后面，然后清空评论", () => {
    const { result } = setup();
    const clear = vi.fn();
    act(() => result.current.setPrompt("总的要求 "));
    act(() => result.current.insertReviewComments({ list: [{ id: "c1", dir: "C:/repo", path: "a.ts", line: 3, side: "new", code: "let x = 1;", text: "这里改名" }], clear }, "C:/repo"));
    expect(result.current.prompt.startsWith("总的要求\n\n")).toBe(true);
    expect(result.current.prompt).toContain("这里改名");
    expect(clear).toHaveBeenCalledTimes(1);
  });

  it("建议回复、起手句、面板「交给 agent」都只填不发", () => {
    const { result } = setup();
    act(() => result.current.acceptSuggestion("继续"));
    expect(result.current.prompt).toBe("继续");
    act(() => result.current.pickStarter("/review "));
    expect(result.current.prompt).toBe("/review ");
    act(() => result.current.setPrompt(""));
    act(() => result.current.insertPanelPrompt("解决冲突"));
    expect(result.current.prompt).toBe("解决冲突");
  });

  it("对话会话页：发出去后只清掉提交的那份；放回输入框时原文在前、附件去重", () => {
    const { result } = setup();
    act(() => {
      result.current.setPrompt("发出去的");
      result.current.setAttachments([file("C:/a.png"), file("C:/b.png")]);
    });
    act(() => result.current.clearSent({ prompt: "发出去的", attachments: [file("C:/a.png")] }));
    expect(result.current.prompt).toBe("");
    expect(result.current.attachments).toEqual([file("C:/b.png")]);
    act(() => result.current.setPrompt("后来打的"));
    act(() => result.current.clearSent({ prompt: "发出去的", attachments: [] }));
    expect(result.current.prompt).toBe("后来打的");
    act(() => result.current.restoreDraft("排队的那句", [file("C:/b.png"), file("C:/c.png")]));
    expect(result.current.prompt).toBe("排队的那句\n\n后来打的");
    expect(result.current.attachments.map((item) => item.path)).toEqual(["C:/c.png", "C:/b.png"]);
  });
});

describe("↑ 召回", () => {
  const items = [userText("u1", "第一句"), userText("u2", "第二句")];

  it("空框 ↑ 往前翻、↓ 往回，翻过最新回到空框", () => {
    const { result, input } = setup({ items });
    let pressed = key(input, "ArrowUp");
    input.value = "";
    act(() => { expect(result.current.recallKey(pressed.event)).toBe(true); });
    expect(pressed.preventDefault).toHaveBeenCalled();
    expect(result.current.prompt).toBe("第二句");
    input.value = "第二句";
    act(() => { result.current.recallKey(key(input, "ArrowUp").event); });
    expect(result.current.prompt).toBe("第一句");
    // 到头了：仍归召回处理，但不再动、也不拦默认行为。
    input.value = "第一句";
    pressed = key(input, "ArrowUp");
    act(() => { expect(result.current.recallKey(pressed.event)).toBe(true); });
    expect(pressed.preventDefault).not.toHaveBeenCalled();
    expect(result.current.prompt).toBe("第一句");
    act(() => { result.current.recallKey(key(input, "ArrowDown").event); });
    expect(result.current.prompt).toBe("第二句");
    act(() => { result.current.recallKey(key(input, "ArrowDown").event); });
    expect(result.current.prompt).toBe("");
    // 退出浏览态后 ↓ 不归召回。
    expect(result.current.recallKey(key(input, "ArrowDown").event)).toBe(false);
  });

  it("有草稿时 ↑ 保持原生光标语义；手动编辑退出浏览态", () => {
    const { result, input } = setup({ items });
    act(() => result.current.setPrompt("草稿"));
    input.value = "草稿";
    expect(result.current.recallKey(key(input, "ArrowUp").event)).toBe(false);
    act(() => result.current.setPrompt(""));
    input.value = "";
    act(() => { result.current.recallKey(key(input, "ArrowUp").event); });
    expect(result.current.prompt).toBe("第二句");
    act(() => result.current.leaveRecall());
    act(() => result.current.setPrompt("第二句改"));
    input.value = "第二句改";
    expect(result.current.recallKey(key(input, "ArrowUp").event)).toBe(false);
  });

  it("浏览态下多行内容只在首行按 ↑ 才翻", () => {
    const { result, input } = setup({ items: [userText("u1", "上\n下"), userText("u2", "再上")] });
    input.value = "";
    act(() => { result.current.recallKey(key(input, "ArrowUp").event); });
    act(() => { result.current.recallKey(key(input, "ArrowUp").event); });
    expect(result.current.prompt).toBe("上\n下");
    input.value = "上\n下";
    input.setSelectionRange(3, 3);
    expect(result.current.recallKey(key(input, "ArrowUp").event)).toBe(false);
  });

  it("换会话时浏览态作废", () => {
    const { result, input, rerender, deps } = setup({ items });
    input.value = "";
    act(() => { result.current.recallKey(key(input, "ArrowUp").event); });
    rerender({ ...deps, items, sessionId: 9 });
    act(() => result.current.setPrompt(""));
    // 作废后 ↓ 不再归召回。
    expect(result.current.recallKey(key(input, "ArrowDown").event)).toBe(false);
  });
});

describe("展开高度", () => {
  it("写长了才算长提示词；清空自动收回展开", () => {
    const input = document.createElement("textarea");
    const ref = { current: input };
    const { result, rerender } = renderHook((props: { prompt: string }) => useComposerHeight({ prompt: props.prompt, view: "chat", promptInputRef: ref }), { initialProps: { prompt: "短" } });
    expect(result.current.promptLong).toBe(false);
    expect(input.style.height).toBe("0px");
    rerender({ prompt: "1\n2\n3\n4" });
    expect(result.current.promptLong).toBe(true);
    act(() => result.current.setComposerExpanded(true));
    expect(result.current.composerExpanded).toBe(true);
    expect(input.style.height).toBe(`${Math.min(Math.round(window.innerHeight * 0.55), 560)}px`);
    rerender({ prompt: "" });
    expect(result.current.composerExpanded).toBe(false);
  });
});
