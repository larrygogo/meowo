import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { PillSelect } from "./PillSelect";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

const shield = (name: string) => <svg data-icon={name} />;

describe("PillSelect 胶囊上的图标", () => {
  it("传了胶囊图标时，不再叠选中项自带的图标（新建会话页权限胶囊曾并排两个盾牌）", () => {
    render(
      <PillSelect
        value="bypass"
        label="权限"
        icon={shield("trigger")}
        options={[
          { value: "default", label: "请求批准", icon: shield("default") },
          { value: "bypass", label: "完全访问", icon: shield("bypass") },
        ]}
        onChange={() => {}}
      />,
    );
    const button = screen.getByRole("button", { name: "权限" });
    expect([...button.querySelectorAll("[data-icon]")].map((el) => el.getAttribute("data-icon"))).toEqual(["trigger"]);
  });

  it("没传胶囊图标时，照旧显示选中项的图标（Agent 选择胶囊靠它显示 logo）", () => {
    render(
      <PillSelect
        value="claude"
        label="Agent"
        variant="model"
        options={[{ value: "claude", label: "Claude Code", icon: shield("claude") }]}
        onChange={() => {}}
      />,
    );
    const button = screen.getByRole("button", { name: "Agent" });
    expect([...button.querySelectorAll("[data-icon]")].map((el) => el.getAttribute("data-icon"))).toEqual(["claude"]);
  });
});

describe("PillSelect 桌面菜单视口钳制与滚动", () => {
  const agents = [
    { value: "claude", label: "Claude Code" },
    { value: "kimi", label: "Kimi Code" },
    { value: "codex", label: "Codex" },
    { value: "antigravity", label: "Antigravity CLI" },
    { value: "opencode", label: "OpenCode" },
    { value: "grok", label: "Grok" },
    { value: "qwen", label: "Qwen Code" },
  ];

  it("下方空间放不下且仍大于上方时，向下展开并按剩余高度钳制 maxHeight 供内滚（新建页 7+ Agent 曾冲出底边无法滚动）", () => {
    vi.spyOn(window, "innerHeight", "get").mockReturnValue(600);
    vi.spyOn(window, "innerWidth", "get").mockReturnValue(800);
    vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockReturnValue(380);
    vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockReturnValue(240);

    render(
      <PillSelect
        value="claude"
        label="Agent"
        variant="model"
        options={agents}
        onChange={() => {}}
        footer={{ label: "安装更多…", onSelect: () => {} }}
      />,
    );
    const button = screen.getByRole("button", { name: "Agent" });
    // 按钮在窗口中上部：below = 600 - 272 - 12 = 316，above = 240 - 12 = 228。
    button.getBoundingClientRect = () => ({ left: 160, right: 280, top: 240, bottom: 272, width: 120, height: 32, x: 160, y: 240, toJSON: () => ({}) });

    fireEvent.click(button);
    const menu = screen.getByRole("menu");
    expect(menu.style.position).toBe("fixed");
    expect(menu.style.top).toBe("278px");
    expect(menu.style.bottom).toBe("auto");
    expect(menu.style.left).toBe("160px");
    expect(menu.style.right).toBe("auto");
    expect(menu.style.maxHeight).toBe("316px");

    // 菜单内部滚动不关闭；外部滚动才关闭。
    fireEvent.scroll(menu);
    expect(screen.queryByRole("menu")).toBeTruthy();
    fireEvent.scroll(document.body);
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("下方空间比上方小且放不下菜单时，自动向上翻转并按上方空间钳制", () => {
    vi.spyOn(window, "innerHeight", "get").mockReturnValue(600);
    vi.spyOn(window, "innerWidth", "get").mockReturnValue(500);
    vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockReturnValue(380);
    vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockReturnValue(260);

    render(
      <PillSelect
        value="claude"
        label="Agent"
        variant="model"
        options={agents}
        onChange={() => {}}
      />,
    );
    const button = screen.getByRole("button", { name: "Agent" });
    // 按钮靠右下：below = 600 - 452 - 12 = 136，above = 420 - 12 = 408；left 360 放不下 260 宽。
    button.getBoundingClientRect = () => ({ left: 360, right: 480, top: 420, bottom: 452, width: 120, height: 32, x: 360, y: 420, toJSON: () => ({}) });

    fireEvent.click(button);
    const menu = screen.getByRole("menu");
    expect(menu.style.position).toBe("fixed");
    expect(menu.style.bottom).toBe(`${600 - 420 + 6}px`);
    expect(menu.style.top).toBe("auto");
    // 水平钳制在窗口右缘内留 6px：500 - 260 - 6 = 234px。
    expect(menu.style.left).toBe("234px");
    expect(menu.style.right).toBe("auto");
    // 上方空间 408 >= 菜单高 380，无需钳制 maxHeight。
    expect(menu.style.maxHeight).toBe("");
  });
});
