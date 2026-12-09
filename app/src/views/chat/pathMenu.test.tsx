// PathMenu 的关闭语义改走 useDismissable、方向键改走 moveMenuFocus（P2-6）：钉住收敛前手写实现的行为。
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { PathMenu, type PathMenuItem } from "./pathMenu";

afterEach(cleanup);

function setup() {
  const onClose = vi.fn();
  const picked: string[] = [];
  const items: (PathMenuItem | "sep")[] = [
    { key: "a", label: "复制", icon: null, onSelect: () => picked.push("a") },
    "sep",
    { key: "b", label: "定位", icon: null, onSelect: () => picked.push("b") },
    { key: "c", label: "打开", icon: null, onSelect: () => picked.push("c") },
  ];
  const onRowClick = vi.fn();
  render(
    <div>
      <button type="button" data-testid="row" onClick={onRowClick}>行</button>
      <PathMenu x={10} y={10} items={items} onClose={onClose} />
    </div>,
  );
  return { onClose, picked, onRowClick };
}

describe("PathMenu（路径菜单）", () => {
  it("挂载即聚焦首项；↑↓ 循环、Home/End 跳首尾，分隔线不占停靠点", () => {
    setup();
    const [a, b, c] = screen.getAllByRole("menuitem");
    const menu = screen.getByRole("menu");
    expect(document.activeElement).toBe(a);
    fireEvent.keyDown(menu, { key: "ArrowDown" });
    expect(document.activeElement).toBe(b);
    fireEvent.keyDown(menu, { key: "End" });
    expect(document.activeElement).toBe(c);
    fireEvent.keyDown(menu, { key: "ArrowDown" });
    expect(document.activeElement).toBe(a);
    fireEvent.keyDown(menu, { key: "ArrowUp" });
    expect(document.activeElement).toBe(c);
    fireEvent.keyDown(menu, { key: "Home" });
    expect(document.activeElement).toBe(a);
  });

  it("Enter 激活焦点项并关闭", () => {
    const { onClose, picked } = setup();
    const menu = screen.getByRole("menu");
    fireEvent.keyDown(menu, { key: "ArrowDown" });
    fireEvent.keyDown(menu, { key: "Enter" });
    expect(picked).toEqual(["b"]);
    expect(onClose).toHaveBeenCalled();
  });

  it("点外用 click 捕获段关闭并拦下这次点击（不穿透到下层行）；pointerdown 不关", () => {
    const { onClose, onRowClick } = setup();
    fireEvent.pointerDown(screen.getByTestId("row"));
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId("row"));
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onRowClick).not.toHaveBeenCalled();
  });

  it("他处右键只关不拦；Esc 关闭并标记 preventDefault；窗口失焦、菜单外滚动关闭，菜单内滚动不关", () => {
    const { onClose } = setup();
    const ctx = new MouseEvent("contextmenu", { bubbles: true, cancelable: true });
    screen.getByTestId("row").dispatchEvent(ctx);
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(ctx.defaultPrevented).toBe(false);

    const esc = new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true });
    document.dispatchEvent(esc);
    expect(onClose).toHaveBeenCalledTimes(2);
    expect(esc.defaultPrevented).toBe(true);

    window.dispatchEvent(new Event("blur"));
    expect(onClose).toHaveBeenCalledTimes(3);

    screen.getByRole("menu").dispatchEvent(new Event("scroll"));
    expect(onClose).toHaveBeenCalledTimes(3);
    screen.getByTestId("row").dispatchEvent(new Event("scroll"));
    expect(onClose).toHaveBeenCalledTimes(4);
  });
});
