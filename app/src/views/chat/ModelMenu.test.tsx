import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ModelMenu } from "./ModelMenu";
import { zh } from "../../i18n/zh";
import { PillSelect } from "./PillSelect";

afterEach(cleanup);

const base = {
  title: "Claude Code",
  items: [{ id: "sonnet", label: "Sonnet" }, { id: "opus", label: "Opus" }],
  currentId: "opus" as string | null,
  probing: false,
  unavailable: null,
  cacheHint: false,
  onSelect: () => {},
  phone: false,
  onClose: () => {},
};

describe("ModelMenu", () => {
  it("当前模型打勾，点它只关菜单不重复切换；点别的才切", () => {
    const onSelect = vi.fn();
    const onClose = vi.fn();
    render(<ModelMenu {...base} onSelect={onSelect} onClose={onClose} />);
    fireEvent.click(screen.getByRole("menuitem", { name: "Opus" }));
    expect(onSelect).not.toHaveBeenCalled();
    expect(onClose).toHaveBeenCalled();
    fireEvent.click(screen.getByRole("menuitem", { name: "Sonnet" }));
    expect(onSelect).toHaveBeenCalledWith("sonnet");
  });

  /// 换模型的代价写在做决定的地方（对照 Kimi），但会话还空着时没有缓存可失效，不说。
  it("会话有内容才提示缓存失效；有更多可选才给更多模型", () => {
    const { rerender } = render(<ModelMenu {...base} />);
    expect(screen.queryByText(/提示词缓存失效/)).toBeNull();
    expect(screen.queryByRole("menuitem", { name: "更多模型…" })).toBeNull();
    const onMore = vi.fn();
    rerender(<ModelMenu {...base} cacheHint onMore={onMore} />);
    expect(screen.getByText(/提示词缓存失效/)).toBeTruthy();
    fireEvent.click(screen.getByRole("menuitem", { name: "更多模型…" }));
    expect(onMore).toHaveBeenCalled();
  });

  it("清单未学到：探测中转圈，读不到给去终端的出口", () => {
    const { rerender } = render(<ModelMenu {...base} items={[]} probing />);
    expect(screen.getByRole("status").textContent).toContain("正在读取模型清单");
    const onGoTerminal = vi.fn();
    rerender(<ModelMenu {...base} items={[]} unavailable="读不到模型清单" onGoTerminal={onGoTerminal} />);
    expect(screen.getByText("读不到模型清单")).toBeTruthy();
    fireEvent.click(screen.getByRole("menuitem", { name: "去终端页切换模型" }));
    expect(onGoTerminal).toHaveBeenCalled();
  });

  it("手机上包成底部面板", () => {
    render(<ModelMenu {...base} phone />);
    expect(document.querySelector(".chat-sheet .chat-model-quick")).toBeTruthy();
  });

  it("模型 ID 作为标签时先格式化再显示", () => {
    render(<ModelMenu {...base} items={[
      { id: "gemini-4-neon-xhigh", label: "gemini-4-neon-xhigh" },
      { id: "claude-opus-5-5-high", label: "claude-opus-5-5-high" },
    ]} currentId={null} />);
    expect(screen.getByRole("menuitem", { name: "Gemini 4 Neon (XHigh)" })).toBeTruthy();
    expect(screen.getByRole("menuitem", { name: "Claude Opus 5.5 (High)" })).toBeTruthy();
    expect(screen.queryByRole("menuitem", { name: "gemini-4-neon-xhigh" })).toBeNull();
  });
});

describe("模型菜单搜索", () => {
  const items = [
    { id: "team-a/gpt-5-5", label: "GPT 5.5", group: "团队" },
    { id: "other", label: "Other", group: "个人" },
    { id: "team-b/gpt-5-5", label: "GPT 5.5", group: "团队" },
    { id: "gpt-5.6", label: "GPT 5.6", group: "个人" },
    { id: "opus", label: "Opus", group: "个人" },
  ];
  const search = () => screen.getByRole("textbox", { name: zh.chat.modelSearchPlaceholder });

  it("同名模型保留来源，按分组、版本和别名筛选，清空后恢复原顺序", () => {
    render(<ModelMenu {...base} items={items} />);
    const input = search();
    expect(document.activeElement).toBe(input);
    expect(screen.getByRole("menuitem", { name: "Opus" }).getAttribute("aria-current")).toBe("true");
    fireEvent.change(input, { target: { value: "团队 GPT5.5 teamB" } });
    expect(screen.getAllByRole("menuitem")).toHaveLength(1);
    expect(screen.getByRole("menuitem", { name: /GPT 5.5.*team-b/ })).toBeTruthy();
    expect(screen.queryByText("个人")).toBeNull();
    fireEvent.change(input, { target: { value: "gpt55" } });
    expect(screen.getByText(zh.chat.modelSearchEmpty)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: zh.settings.searchClear }));
    expect(document.activeElement).toBe(input);
    expect(screen.getAllByRole("menuitem").map((row) => row.querySelector(".chat-model-item-name")?.textContent))
      .toEqual(["GPT 5.5", "GPT 5.5", "Other", "GPT 5.6", "Opus"]);
  });

  it("输入法回车和空结果不触发操作，键盘按显示顺序选择且不会误触更多模型", () => {
    const onChange = vi.fn();
    render(<PillSelect variant="catalog" label="模型" value="opus"
      options={items.map((item) => ({ ...item, value: item.id }))} onChange={onChange} />);
    const trigger = screen.getByRole("button", { name: "模型" });
    fireEvent.click(trigger);
    const input = search();
    expect(fireEvent.keyDown(input, { key: "g" })).toBe(true);
    expect(fireEvent.keyDown(input, { key: "Home" })).toBe(true);
    fireEvent.change(input, { target: { value: "不存在" } });
    fireEvent.keyDown(input, { key: "Enter" });
    fireEvent.change(input, { target: { value: "gpt5" } });
    fireEvent.keyDown(input, { key: "ArrowDown" });
    expect(document.activeElement).toBe(input);
    expect(document.getElementById(input.getAttribute("aria-activedescendant")!)?.textContent).toContain("team-b");
    fireEvent.keyDown(input, { key: "Enter", keyCode: 229 });
    expect(onChange).not.toHaveBeenCalled();
    fireEvent.keyDown(input, { key: "Enter" });
    expect(onChange).toHaveBeenCalledExactlyOnceWith("team-b/gpt-5-5");
    expect(document.activeElement).toBe(trigger);
    fireEvent.click(trigger);
    fireEvent.keyDown(search(), { key: "Escape" });
    expect(document.activeElement).toBe(trigger);
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("手机不自动弹键盘，搜索保留禁用原因、收藏和思考档位", () => {
    const onSelect = vi.fn();
    render(<ModelMenu {...base} items={items} phone blocked="暂时无法切换" onSelect={onSelect}
      starred={[{ id: "provider:kimi", label: "默认模型", detail: "Kimi" }]}
      effort={{ current: "low", levels: ["low", "high"], onPick: vi.fn() }} />);
    const input = search();
    expect(document.activeElement).not.toBe(input);
    fireEvent.change(input, { target: { value: "5.6" } });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(onSelect).not.toHaveBeenCalled();
    expect(screen.getByText("暂时无法切换")).toBeTruthy();
    expect(screen.getByRole("radiogroup").closest(".chat-sheet-foot")).toBeTruthy();
    expect(screen.queryByText("已收藏")).toBeNull();
    fireEvent.change(input, { target: { value: "kimi" } });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(onSelect).toHaveBeenCalledExactlyOnceWith("provider:kimi");
  });
});

describe("ModelMenu 收藏段", () => {
  /// 对照 Kimi 的 starredModels：模型市场里收藏的其他引擎置顶，附引擎名区分同名的「默认模型」。
  it("收藏的其他引擎置顶并带引擎名", () => {
    const onSelect = vi.fn();
    render(<ModelMenu {...base} starred={[{ id: "provider:codex", label: "默认模型", detail: "Codex" }]} onSelect={onSelect} />);
    expect(screen.getByText("已收藏")).toBeTruthy();
    fireEvent.click(screen.getByRole("menuitem", { name: /默认模型/ }));
    expect(onSelect).toHaveBeenCalledWith("provider:codex");
  });
});

describe("ModelMenu 思考程度", () => {
  it("手机把思考档放在滚动区外，桌面仍在菜单里显示一次", () => {
    const onPick = vi.fn();
    const effort = { levels: ["low", "medium", "high", "xhigh", "max"], current: "high", onPick };
    const { rerender } = render(<ModelMenu {...base} phone effort={effort} />);
    expect(screen.getByRole("radiogroup").closest(".chat-sheet-foot")).toBeTruthy();
    fireEvent.click(screen.getByRole("radio", { name: "Max" }));
    expect(onPick).toHaveBeenCalledWith("max");
    rerender(<ModelMenu {...base} phone />);
    expect(document.querySelector(".chat-sheet-foot")).toBeNull();
    rerender(<ModelMenu {...base} effort={effort} />);
    expect(screen.getByRole("radiogroup").closest("[role=menu]")).toBeTruthy();
  });

  it("给了档位才显示分段；当前档不重复切换，忙时禁用", () => {
    const onPick = vi.fn();
    const { rerender } = render(<ModelMenu {...base} />);
    expect(screen.queryByRole("radiogroup")).toBeNull();
    rerender(<ModelMenu {...base} effort={{ levels: ["low", "high", "xhigh", "max"], current: "high", busy: false, onPick }} />);
    expect(screen.getByRole("radio", { name: "XHigh" })).toBeTruthy();
    fireEvent.click(screen.getByRole("radio", { name: "High" }));
    expect(onPick).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("radio", { name: "Max" }));
    expect(onPick).toHaveBeenCalledWith("max");
    // 切换在途：aria-disabled 而不是 disabled（走查 C-1 同类：disabled 会把正聚焦的档位钮的焦点踢到 body），
    // 点了不再触发。
    rerender(<ModelMenu {...base} effort={{ levels: ["low", "high"], current: "high", busy: true, onPick }} />);
    const low = screen.getByRole("radio", { name: "Low" }) as HTMLButtonElement;
    expect(low.getAttribute("aria-disabled")).toBe("true");
    expect(low.disabled).toBe(false);
    low.focus();
    fireEvent.click(low);
    expect(onPick).toHaveBeenCalledTimes(1);
    expect(document.activeElement).toBe(low);
  });

  it("菜单不自行拦忙碌点击：选择与档位交给上层排队，其他引擎也一样", () => {
    const onSelect = vi.fn();
    const onPick = vi.fn();
    render(<ModelMenu {...base} onSelect={onSelect}
      items={[{ id: "opus", label: "Opus" }, { id: "sonnet", label: "Sonnet" }]} currentId="opus"
      starred={[{ id: "provider:kimi", label: "默认模型", detail: "Kimi" }]}
      effort={{ levels: ["low", "high"], current: "high", busy: false, onPick }} />);
    fireEvent.click(screen.getByRole("menuitem", { name: "Sonnet" }));
    fireEvent.click(screen.getByRole("radio", { name: "Low" }));
    expect(onSelect).toHaveBeenCalledWith("sonnet");
    expect(onPick).toHaveBeenCalledWith("low");
    fireEvent.click(screen.getByRole("menuitem", { name: /默认模型/ }));
    expect(onSelect).toHaveBeenCalledWith("provider:kimi");
  });
});
