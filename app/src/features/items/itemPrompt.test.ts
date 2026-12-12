import { describe, expect, it } from "vitest";
import type { ItemDto } from "../../api";
import { buildChildSessionPrompt, buildStartItemPrompt, itemHasRichProgress } from "./itemPrompt";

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
});
