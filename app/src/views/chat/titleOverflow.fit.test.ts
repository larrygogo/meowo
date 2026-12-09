// 标题栏按实测宽度收进 ⋯（验收 #24，做空审查 p24/p24c：写死门限在开面板、缩放 124%/150% 时出界）。
// 收起算法是通用插槽的 fitSlot / planSlot；各项的 id 与 collapse 直接取自生产的标题栏贡献项
// （各功能的 use*TitleItems，汇总方式同 ChatWindow），不另写一份收起规则：手机上「改动」胶囊不收这条，
// 改坏 Git 贡献项本身才会被这里抓到（D10，redteam-6 问题 2）。
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, renderHook } from "@testing-library/react";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(() => Promise.resolve(null)) }));
import { useGitTitleItems } from "../../features/changes/titleBarItems";
import { useMemoryTitleItems } from "../../features/memory/titleBarItems";
import { useOpenWithTitleItems } from "../../features/openWith/titleBarItems";
import { useSessionActionTitleItems } from "../../features/sessionActions/titleBarItems";
import { usePanelTitleItems } from "../../features/sidePanel/titleBarItems";
import { useTerminalViewTitleItems } from "../../features/terminalView/titleBarItems";
import { TITLE_COMPACT_ORDER, TITLE_OVERFLOW_ORDER } from "../../features/titleBar/titleOverflow";
import { fitSlot, planSlot, sameSet, type SlotCompactSaving, type SlotLayout, type SlotPlanLayout } from "../../features/toolbarSlot/fit";
import type { ToolbarItem } from "../../features/toolbarSlot/types";

const setRemote = (on: boolean) => { (globalThis as Record<string, unknown>).__MEOWO_REMOTE__ = on || undefined; };
afterEach(() => { cleanup(); setRemote(false); });

const noop = () => {};
/** 生产的标题栏贡献项（全部项都给齐）。只借它们的 id 和 collapse；栏上摆了哪些、各多宽由用例的宽度表定。 */
function titleItems(remote: boolean): ToolbarItem[] {
  setRemote(remote);
  const { result, unmount } = renderHook(() => [
    ...useSessionActionTitleItems({ archive: { busy: false, onClick: noop }, end: { busy: false, onClick: noop } }),
    ...useOpenWithTitleItems({ cwd: "C:\\repo", onError: noop }),
    ...useGitTitleItems({
      cwd: "C:\\repo", gitSummary: { gitAvailable: true, isRepo: true, branch: "main", ahead: 0, behind: 0, files: [] } as never,
      changesOpen: false, panelOpen: false, onToggleChanges: noop,
    }),
    ...useMemoryTitleItems({ sessionId: 1 }),
    ...useTerminalViewTitleItems({ terminalOn: false, onToggleTerminal: noop }),
    ...usePanelTitleItems({ cwd: "C:\\repo", info: { open: false, onToggle: noop }, panelOpen: false, onTogglePanel: noop }),
  ]);
  const items = result.current;
  unmount();
  return items;
}

type Id = "archive" | "end" | "open" | "git" | "pr" | "memory" | "terminal" | "info" | "panel";
type Widths = Partial<Record<Id, number>>;
/** 改前 fixed 数组的两项（结束会话、面板开关）现在也是贡献项（collapse=null），宽度照旧 72、28。 */
const widths = (w: Widths = {}): Widths => ({ archive: 28, end: 72, open: 28, git: 28, pr: 28, terminal: 28, info: 28, panel: 28, ...w });
const without = (w: Widths, id: Id): Widths => { const out = { ...w }; delete out[id]; return out; };

function slotItems(w: Widths, remote: boolean): SlotLayout["items"] {
  return titleItems(remote)
    .filter((item) => w[item.id as Id] != null)
    .map((item) => ({ id: item.id, width: w[item.id as Id]!, collapse: item.collapse }));
}

const layout = (available: number, over: { gap?: number; titleMin?: number; w?: Widths; remote?: boolean } = {}): SlotLayout => ({
  available, gap: over.gap ?? 14, titleMin: over.titleMin ?? 144, items: slotItems(over.w ?? widths({ open: 56, git: 101, pr: 60 }), over.remote ?? false),
});
// 全显示所需：144 + 72 + 28 + (28+56+101+60+28+28) + 14×8 = 657
const fits = (l: SlotLayout, hidden: Set<string>) => {
  const shown = l.items.filter((item) => !hidden.has(item.id));
  const n = 1 + shown.length;
  return l.titleMin + shown.reduce((a, b) => a + b.width, 0) + l.gap * (n - 1) <= l.available;
};

describe("fitSlot（标题栏贡献项）", () => {
  it("没量到（0 宽）时全部留在栏上", () => {
    expect(fitSlot(layout(0)).size).toBe(0);
    expect(fitSlot(layout(Number.NaN)).size).toBe(0);
  });

  it("放得下就一项都不收", () => {
    expect(fitSlot(layout(657.5)).size).toBe(0);
  });

  it("按优先级从 PR 开始收，只收到刚好放下为止", () => {
    expect([...fitSlot(layout(650))]).toEqual(["pr"]);
    expect([...fitSlot(layout(560))]).toEqual(["pr", "open"]);
  });

  it("每个宽度下结果都放得下，且越窄收得越多（单调）", () => {
    let prev = new Set<string>();
    for (let w = 700; w >= 300; w -= 7) {
      const l = layout(w);
      const hidden = fitSlot(l);
      if (w >= 144 + 72 + 28 + 14 * 2) expect(fits(l, hidden)).toBe(true);
      for (const key of prev) expect(hidden.has(key)).toBe(true);
      prev = hidden;
    }
  });

  it("同样栏宽，按钮按 150% 缩放变宽时要多收（原门限表不看缩放）", () => {
    const base = layout(600);
    const zoomed = layout(600, { gap: 21, w: widths({ end: 108, panel: 42, archive: 42, open: 84, git: 150, pr: 90, terminal: 42, info: 42 }) });
    expect(fitSlot(zoomed).size).toBeGreaterThan(fitSlot(base).size);
    expect(fits(zoomed, fitSlot(zoomed))).toBe(true);
  });

  it("英文按钮更宽时多收（原门限表不分语言）", () => {
    const zh = layout(600);
    const en = layout(600, { w: widths({ end: 110, panel: 28, open: 56, git: 101, pr: 120 }) });
    expect(fitSlot(en).size).toBeGreaterThanOrEqual(fitSlot(zh).size);
    expect(fits(en, fitSlot(en))).toBe(true);
  });

  it("手机上改动胶囊不收；不存在的项不占名额", () => {
    const hidden = fitSlot(layout(300, { remote: true }));
    expect(hidden.has("git")).toBe(false);
    const noPr = fitSlot(layout(600, { w: without(widths({ open: 56, git: 101 }), "pr") }));
    expect(noPr.has("pr")).toBe(false);
  });

  it("收起顺序：改动数最后收，面板开关、结束会话不在表里", () => {
    expect(TITLE_OVERFLOW_ORDER[TITLE_OVERFLOW_ORDER.length - 1]).toBe("git");
    expect([...fitSlot(layout(320, { w: widths({ open: 56, git: 101, pr: 60, memory: 40 }) }))].sort()).toEqual([...TITLE_OVERFLOW_ORDER].sort());
  });

  it("sameSet 判同组，供 setState 原样返回不重渲染", () => {
    expect(sameSet(new Set(["pr", "open"]), new Set(["open", "pr"]))).toBe(true);
    expect(sameSet(new Set(["pr"]), new Set(["open"]))).toBe(false);
  });
});

// 标题最后才省略（界面打磨第二轮 chat-1 / chat-2 / panels-14）：纯信息排在功能之前收。
// 数字取自实拍：1280 宽开面板带 PR 时标题栏内容盒 764px；改前这里一样没收，标题 69px、分支名 94px。
describe("planSlot（标题栏贡献项）", () => {
  const plan = (available: number, over: { gap?: number; titleMin?: number; titleWant?: number; w?: Widths; savings?: SlotCompactSaving[] } = {}): SlotPlanLayout => ({
    available, gap: over.gap ?? 6, titleMin: over.titleMin ?? 156, titleWant: over.titleWant ?? 300,
    items: slotItems(over.w ?? widths({ open: 56, git: 190, pr: 104 }), false),
    compactOrder: TITLE_COMPACT_ORDER,
    // 「结束会话」字样省下的宽度记在 end 头上（改前记在 fixed[0]，就是结束会话）。
    savings: over.savings ?? [
      { step: "prState", owner: "pr", saving: 46 },
      { step: "branch", owner: "git", saving: 100 },
      { step: "project", owner: "title", saving: 80 },
      { step: "endLabel", owner: "end", saving: 44 },
    ],
  });
  // 一档不收所需：300 + 72 + 28 + (28+56+190+104+28+28) + 6×8 = 882

  it("放得下就什么都不收", () => {
    const out = planSlot(plan(882.5));
    expect(out.compact.size).toBe(0);
    expect(out.hidden.size).toBe(0);
  });

  it("1280 宽开面板带 PR（内容盒 764）：收结束会话字样、PR 状态字和分支名，项目名与标题完整，功能一颗不少", () => {
    const out = planSlot(plan(764));
    expect([...out.compact]).toEqual(["endLabel", "prState", "branch"]);
    expect(out.hidden.size).toBe(0);
  });

  it("信息按顺序收：结束会话只留图标 → PR 状态字 → 分支名 → 项目名", () => {
    expect(TITLE_COMPACT_ORDER).toEqual(["endLabel", "prState", "branch", "project"]);
    expect([...planSlot(plan(840)).compact]).toEqual(["endLabel"]);
    expect([...planSlot(plan(700)).compact]).toEqual(["endLabel", "prState", "branch"]);
    expect([...planSlot(plan(640)).compact]).toEqual(TITLE_COMPACT_ORDER);
  });

  it("信息没收完之前，功能按钮不进 ⋯；收完还不够才按保底宽收功能", () => {
    for (let w = 900; w >= 300; w -= 5) {
      const out = planSlot(plan(w));
      if (out.hidden.size > 0) expect(out.compact.size).toBe(TITLE_COMPACT_ORDER.length);
    }
    // 信息全收后其余共 28+28+28+56+90+58+28+28 + 6×8 = 392，加保底 156 = 548
    expect(planSlot(plan(548.5)).hidden.size).toBe(0);
    expect([...planSlot(plan(540)).hidden]).toEqual(["pr"]);
  });

  it("150% 缩放的 620 窗（内容盒 511、各项放大 1.5 倍）：结束会话收成图标，改前固定门限 400 进不去", () => {
    const zoomed = plan(511, {
      gap: 9, titleMin: 234, titleWant: 330,
      w: without(widths({ end: 107, panel: 42, archive: 42, open: 84, git: 285, terminal: 42, info: 42 }), "pr"),
      savings: [{ step: "branch", owner: "git", saving: 150 }, { step: "endLabel", owner: "end", saving: 65 }],
    });
    const out = planSlot(zoomed);
    expect(out.compact.has("endLabel")).toBe(true);
    expect(out.compact.has("branch")).toBe(true);
  });

  it("短标题不为自己多争位置：按保底宽算", () => {
    const out = planSlot(plan(764, { titleWant: 90 }));
    expect(out.compact.size).toBe(0);
  });

  it("没量到（0 宽）时什么都不收", () => {
    const out = planSlot(plan(0));
    expect(out.compact.size + out.hidden.size).toBe(0);
  });
});
