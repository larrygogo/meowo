import { describe, expect, it } from "vitest";
import type { ItemDto } from "../../api";
import {
  buildChildSessionPrompt,
  buildStartItemPrompt,
  draftAttachmentsToItem,
  isItemContextIntact,
  itemContextBlock,
  itemDraftPatch,
  itemHasRichProgress,
  splitDraftTitleAndNote,
} from "./itemPrompt";

const sampleItem: ItemDto = {
  id: 7,
  workspaceCwd: "C:/work/meowo",
  title: "修复手机页上滑回弹",
  note: "长对话快速滑动时视口会跳回上一段。",
  plan: "1. 补齐 contain-intrinsic-size\n2. 实机回归验证",
  conclusion: "根因是 content-visibility 缺少高度预估",
  attachments: [
    { kind: "image", path: "C:/meowo/images/sent/shot.png", name: "shot.png" },
  ],
  sourceLabel: "Claude Code · 排查列表性能",
  sourceSessionId: 12,
  done: false,
  doneAt: null,
  createdAt: 1000,
  updatedAt: 2000,
  sessions: [
    { itemId: 7, sessionId: 21, role: "main", summary: "", createdAt: 1100 },
  ],
  ledger: [
    { id: 1, itemId: 7, externalId: "root", text: "定位回弹根因", note: "", status: "done", orderIdx: 0, createdAt: 1100, updatedAt: 1200 },
    { id: 2, itemId: 7, externalId: "fix", text: "修复样式并验证", note: "重点测 iOS Safari", status: "active", orderIdx: 1, createdAt: 1200, updatedAt: 1300 },
  ],
};

describe("itemPrompt", () => {
  it("buildStartItemPrompt carries title, note, plan, conclusion and image attachments", () => {
    const out = buildStartItemPrompt(sampleItem);
    expect(out.prompt).toContain("修复手机页上滑回弹");
    expect(out.prompt).toContain("长对话快速滑动时视口会跳回上一段。");
    expect(out.prompt).toContain("补齐 contain-intrinsic-size");
    expect(out.prompt).toContain("根因是 content-visibility 缺少高度预估");
    expect(out.attachments).toEqual([
      { path: "C:/meowo/images/sent/shot.png", name: "shot.png", image: true },
    ]);
  });

  it("buildChildSessionPrompt includes focus entry or active ledger items", () => {
    const focused = buildChildSessionPrompt(sampleItem, sampleItem.ledger[1]);
    expect(focused.prompt).toContain("主线事项：修复手机页上滑回弹");
    expect(focused.prompt).toContain("本次聚焦推进：修复样式并验证");
    expect(focused.prompt).toContain("重点测 iOS Safari");
    expect(focused.prompt).toContain("前序结论");

    const general = buildChildSessionPrompt(sampleItem, null);
    expect(general.prompt).toContain("未完成进展");
    expect(general.prompt).toContain("修复样式并验证");
    expect(general.prompt).not.toContain("定位回弹根因");
  });

  it("itemHasRichProgress stays false for plain single-session Q&A", () => {
    const plain: ItemDto = {
      ...sampleItem,
      plan: "",
      conclusion: "",
      ledger: [],
    };
    expect(itemHasRichProgress(plain)).toBe(false);
    expect(itemHasRichProgress(sampleItem)).toBe(true);
  });

  it("splitDraftTitleAndNote splits first line into title and keeps rest in note", () => {
    expect(splitDraftTitleAndNote("排查手机断线重连\n具体现象：切回前台丢光标", [], "未命名草稿")).toEqual({
      title: "排查手机断线重连",
      note: "具体现象：切回前台丢光标",
    });
    expect(splitDraftTitleAndNote("单行草稿", [], "未命名草稿")).toEqual({
      title: "单行草稿",
      note: "",
    });
    expect(
      splitDraftTitleAndNote("", [{ path: "C:/tmp/shot.png", name: "shot.png", image: true }], "未命名草稿"),
    ).toEqual({
      title: "shot.png",
      note: "",
    });
  });

  it("首行超过 120 字时存回再打开，全文不丢也不重复", () => {
    const text = `${"长".repeat(130)}\n第二行`;
    const { title, note } = splitDraftTitleAndNote(text, [], "未命名草稿");
    expect(title).toBe("长".repeat(120));
    expect(buildStartItemPrompt({ ...sampleItem, title, note, plan: "", conclusion: "" }).prompt).toBe(text);
  });

  it("带分隔标记的方案与结论：改正文或文末追加不丢字段，改块内才覆盖，删标记保守保留", () => {
    const context = itemContextBlock(sampleItem);
    const { prompt } = buildStartItemPrompt(sampleItem);
    // 改块前正文
    expect(itemDraftPatch(prompt.replace("跳回上一段", "跳动"), [], context, "未命名草稿")).toEqual({
      title: sampleItem.title, note: "长对话快速滑动时视口会跳动。", attachments: [],
    });
    // 在闭合标记之后追加文字：不应误清空 plan / conclusion
    const appended = itemDraftPatch(`${prompt}\n已确认`, [], context, "未命名草稿");
    expect(appended).not.toHaveProperty("plan");
    expect(appended).not.toHaveProperty("conclusion");
    expect(appended.note).toContain("已确认");
    expect(isItemContextIntact(`${prompt}\n已确认`, context)).toBe(true);
    // 改动分隔块内部文字：以改后全文为准并清掉原字段避免重开重复
    const editedInner = prompt.replace("高度预估", "高度预估（已核实）");
    expect(isItemContextIntact(editedInner, context)).toBe(false);
    const edited = itemDraftPatch(editedInner, [], context, "未命名草稿");
    expect(edited).toMatchObject({ plan: "", conclusion: "" });
    expect(edited.note).toContain("高度预估（已核实）");
    // 用户误删分隔标记：保守保留原 plan / conclusion，提示上下文已改动
    const broken = prompt.replace("=== 事项背景结束 ===", "");
    expect(isItemContextIntact(broken, context)).toBe(false);
    const brokenPatch = itemDraftPatch(broken, [], context, "未命名草稿");
    expect(brokenPatch).not.toHaveProperty("plan");
    expect(brokenPatch).not.toHaveProperty("conclusion");
  });

  it("draftAttachmentsToItem maps image and file attachments cleanly", () => {
    expect(
      draftAttachmentsToItem([
        { path: "C:/tmp/a.png", name: "a.png", image: true },
        { path: "C:/tmp/spec.md", name: "spec.md", image: false },
      ]),
    ).toEqual([
      { kind: "image", path: "C:/tmp/a.png", name: "a.png" },
      { kind: "file", path: "C:/tmp/spec.md", name: "spec.md" },
    ]);
  });
});
