// 通用工具栏插槽（D9）：排序、when 过滤、按宽度收起、⋯ 菜单展开、永不收项、信息档。
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import { useRef } from "react";
import { arrangeSlot, fitSlot, planSlot } from "./fit";
import { slotMenu, ToolbarSlotItems, useToolbarSlot } from "./ToolbarSlot";
import type { ToolbarItem } from "./types";

afterEach(() => { cleanup(); vi.restoreAllMocks(); });

const item = (id: string, over: Partial<ToolbarItem> = {}): ToolbarItem => ({
  id, group: "1_a", order: 0, when: true, collapse: null, render: () => <button type="button" className={`btn-${id}`}>{id}</button>, ...over,
});

describe("arrangeSlot：排序与过滤", () => {
  it("按 group → order 排；navigation 组最前；同 order 保持贡献先后", () => {
    const out = arrangeSlot([
      item("c", { group: "2_b", order: 1 }),
      item("a", { group: "1_a", order: 20 }),
      item("nav", { group: "navigation", order: 99 }),
      item("b", { group: "1_a", order: 10 }),
      item("d1", { group: "2_b", order: 5 }),
      item("d2", { group: "2_b", order: 5 }),
    ]);
    expect(out.map((x) => x.id)).toEqual(["nav", "b", "a", "c", "d1", "d2"]);
  });

  it("when=false 的项不出现", () => {
    expect(arrangeSlot([item("a"), item("b", { when: false }), item("c")]).map((x) => x.id)).toEqual(["a", "c"]);
  });
});

describe("fitSlot / planSlot：按宽度收起", () => {
  const layout = (available: number) => ({
    available, gap: 10, titleMin: 100,
    items: [
      { id: "fixed:0", width: 30, collapse: null },
      { id: "x", width: 50, collapse: 2 },
      { id: "y", width: 50, collapse: 1 },
      { id: "z", width: 50, collapse: 3 },
      { id: "end", width: 40, collapse: null },
    ],
  });
  // 全放下：100 + 30+50+50+50+40 + 10×5 = 370

  it("放得下不收；放不下按 collapse 从小到大收，只收到放下为止，结果按收起先后排列", () => {
    expect(fitSlot(layout(370.5)).size).toBe(0);
    expect([...fitSlot(layout(360))]).toEqual(["y"]);
    expect([...fitSlot(layout(300))]).toEqual(["y", "x"]);
  });

  it("永不收的项（collapse=null）再窄也不收；没量到（0 宽）一律留在栏上", () => {
    expect([...fitSlot(layout(10))]).toEqual(["y", "x", "z"]);
    expect(fitSlot(layout(0)).size).toBe(0);
  });

  it("信息档先于功能收，省下的宽度记在 id 头上", () => {
    const plan = planSlot({
      ...layout(330), titleWant: 100, compactOrder: ["label", "info"],
      savings: [{ step: "label", owner: "end", saving: 20 }, { step: "info", owner: "x", saving: 30 }],
    });
    expect([...plan.compact]).toEqual(["label", "info"]);
    expect(plan.hidden.size).toBe(0);
    const tight = planSlot({
      ...layout(300), titleWant: 100, compactOrder: ["label", "info"],
      savings: [{ step: "label", owner: "end", saving: 20 }, { step: "info", owner: "x", saving: 30 }],
    });
    // 信息全收后 320 > 299.5，只再收 collapse 最小的 y 就够了
    expect([...tight.compact]).toEqual(["label", "info"]);
    expect([...tight.hidden]).toEqual(["y"]);
  });
});

describe("slotMenu：收起的项展开成 ⋯ 菜单行", () => {
  it("按栏上顺序；一项可展开成多行（如打开方式每个编辑器一行），group 缺省是 id；没有 menu 的不出行", () => {
    const items = arrangeSlot([
      item("open", { order: 1, collapse: 2, menu: () => [
        { key: "open:code", label: "VS Code", icon: null, onClick: () => {} },
        { key: "open:files", label: "Files", icon: null, onClick: () => {} },
      ] }),
      item("archive", { order: 0, collapse: 1 }),
      item("info", { order: 2, collapse: 3, menu: () => [{ key: "info", label: "Info", icon: null, onClick: () => {}, checked: true }] }),
      item("shown", { order: 3, collapse: 4, menu: () => [{ key: "shown", label: "Shown", icon: null, onClick: () => {} }] }),
    ]);
    const menu = slotMenu(items, new Set(["info", "open", "archive"]));
    expect(menu.map((m) => [m.key, m.group])).toEqual([["open:code", "open"], ["open:files", "open"], ["info", "info"]]);
    expect(menu[2].checked).toBe(true);
  });
});

// jsdom 没有布局：栏报成指定宽，每个按钮 40px。
function fakeWidth(width: number) {
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    const w = this.classList.contains("bar") ? width : this.tagName === "BUTTON" ? 40 : this.dataset.overflowKey ? 40 : 0;
    return { width: w, height: 28, top: 0, left: 0, right: w, bottom: 28, x: 0, y: 0, toJSON: () => ({}) } as DOMRect;
  });
}

function Bar({ items }: { items: ToolbarItem[] }) {
  const ref = useRef<HTMLDivElement>(null);
  const slot = useToolbarSlot(ref, items);
  return (
    <>
      <div className="bar" ref={ref}><ToolbarSlotItems items={slot.items} hidden={slot.hidden} wrapperClassName="slot" /></div>
      <ul data-testid="menu">{slot.menu.map((m) => <li key={m.key}>{m.label}</li>)}</ul>
    </>
  );
}

describe("ToolbarSlotItems + useToolbarSlot", () => {
  const items = () => [
    item("pinned", { order: 0 }),
    item("open", { order: 1, collapse: 1, menu: () => [
      { key: "open:a", label: "用 A 打开", icon: null, onClick: () => {} },
      { key: "open:b", label: "用 B 打开", icon: null, onClick: () => {} },
    ] }),
    item("git", { order: 2, collapse: 2, menu: () => [{ key: "git", label: "改动", icon: null, onClick: () => {} }] }),
    item("gone", { order: 3, when: false, collapse: 0 }),
  ];

  it("永不收的项不加包裹，直接是容器的子元素；可收起项包一层带 data-overflow-key 的外壳；when=false 不渲染", () => {
    fakeWidth(1000);
    render(<Bar items={items()} />);
    const bar = document.querySelector(".bar")!;
    expect([...bar.children].map((el) => el.className)).toEqual(["btn-pinned", "slot", "slot"]);
    expect([...bar.querySelectorAll("[data-overflow-key]")].map((el) => (el as HTMLElement).dataset.overflowKey)).toEqual(["open", "git"]);
    expect(document.querySelector(".btn-gone")).toBeNull();
    expect(screen.getByTestId("menu").children.length).toBe(0);
  });

  it("放不下：按 collapse 收进 ⋯，收起的项留在 DOM 里但 aria-hidden + inert；打开方式展开成两行", () => {
    // 三颗各 40，间距 0：120 放不下 85，收 open（40）后 80 放得下
    fakeWidth(85);
    render(<Bar items={items()} />);
    const open = document.querySelector('[data-overflow-key="open"]')!;
    expect(open.getAttribute("aria-hidden")).toBe("true");
    expect(open.hasAttribute("inert")).toBe(true);
    expect(document.querySelector('[data-overflow-key="git"]')!.hasAttribute("aria-hidden")).toBe(false);
    expect([...screen.getByTestId("menu").children].map((li) => li.textContent)).toEqual(["用 A 打开", "用 B 打开"]);
  });

  it("再窄也只收可收起项：永不收的留在栏上", () => {
    fakeWidth(10);
    render(<Bar items={items()} />);
    expect(document.querySelector(".btn-pinned")!.closest("[aria-hidden=true]")).toBeNull();
    expect([...screen.getByTestId("menu").children].map((li) => li.textContent)).toEqual(["用 A 打开", "用 B 打开", "改动"]);
  });

  it("永不收但带 selector 型信息档的项（如手机上的改动胶囊）照样包量宽外壳，再窄也不收；label 型的不包", () => {
    fakeWidth(10);
    render(<Bar items={[
      item("chip", { order: 0, compact: [{ step: "branch", selector: ".branch" }] }),
      item("end", { order: 1, compact: [{ step: "endLabel", host: ".btn-end", label: ".label" }] }),
      item("open", { order: 2, collapse: 1 }),
    ]} />);
    const chip = document.querySelector('[data-overflow-key="chip"]')!;
    expect(chip.querySelector(".btn-chip")).not.toBeNull();
    expect(chip.hasAttribute("aria-hidden")).toBe(false);
    expect(document.querySelector(".btn-end")!.parentElement!.classList.contains("bar")).toBe(true);
    expect(document.querySelector('[data-overflow-key="open"]')!.getAttribute("aria-hidden")).toBe("true");
  });

  it("全部永不收（如输入框底栏）：不量宽、不包外壳，只按顺序摆", () => {
    const spy = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect");
    render(<Bar items={[item("send", { group: "9_send" }), item("add", { group: "1_add" }), item("model", { group: "3_model" })]} />);
    expect([...document.querySelector(".bar")!.children].map((el) => el.className)).toEqual(["btn-add", "btn-model", "btn-send"]);
    expect(spy).not.toHaveBeenCalled();
  });
});
