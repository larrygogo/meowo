// radiogroup 的 roving 键盘：Segmented / SwatchPicker / FontSizeSlider 共用 radioGroupKeyDown（P2-6）。
import { useState, type ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { FontSizeSlider, Segmented, SwatchPicker } from "./widgets";
import { STICKER_COLOR_KEYS } from "../../appearance";

afterEach(cleanup);

function Controlled<T>({ initial, children }: { initial: T; children: (value: T, set: (v: T) => void) => ReactNode }) {
  const [value, setValue] = useState(initial);
  return <>{children(value, setValue)}</>;
}

describe("Segmented（radiogroup 方向键）", () => {
  const options = [
    { value: "a", label: "甲" },
    { value: "b", label: "乙" },
    { value: "c", label: "丙" },
  ];

  it("→↓ 下一项、←↑ 上一项，两端循环；移动即选中并搬焦点；只有选中项在 Tab 序里", () => {
    const onChange = vi.fn();
    render(
      <Controlled initial="a">
        {(v, set) => <Segmented value={v} options={options} label="组" onChange={(x) => { set(x); onChange(x); }} />}
      </Controlled>,
    );
    const radio = (name: string) => screen.getByRole("radio", { name });
    expect(radio("甲").tabIndex).toBe(0);
    expect(radio("乙").tabIndex).toBe(-1);

    fireEvent.keyDown(radio("甲"), { key: "ArrowRight" });
    expect(onChange).toHaveBeenLastCalledWith("b");
    expect(document.activeElement).toBe(radio("乙"));
    fireEvent.keyDown(radio("乙"), { key: "ArrowDown" });
    expect(onChange).toHaveBeenLastCalledWith("c");
    fireEvent.keyDown(radio("丙"), { key: "ArrowDown" });
    expect(onChange).toHaveBeenLastCalledWith("a");
    expect(document.activeElement).toBe(radio("甲"));
    fireEvent.keyDown(radio("甲"), { key: "ArrowLeft" });
    expect(onChange).toHaveBeenLastCalledWith("c");
    fireEvent.keyDown(radio("丙"), { key: "ArrowUp" });
    expect(onChange).toHaveBeenLastCalledWith("b");
    expect(radio("乙").tabIndex).toBe(0);
  });

  it("Home/End 跳首尾；Enter/空格重选当前项不顺移；其它键不处理", () => {
    const onChange = vi.fn();
    render(<Segmented value="b" options={options} label="组" onChange={onChange} />);
    const b = screen.getByRole("radio", { name: "乙" });
    fireEvent.keyDown(b, { key: "End" });
    expect(onChange).toHaveBeenLastCalledWith("c");
    fireEvent.keyDown(b, { key: "Home" });
    expect(onChange).toHaveBeenLastCalledWith("a");
    fireEvent.keyDown(b, { key: "Enter" });
    expect(onChange).toHaveBeenLastCalledWith("b");
    fireEvent.keyDown(b, { key: " " });
    expect(onChange).toHaveBeenLastCalledWith("b");
    const calls = onChange.mock.calls.length;
    const tab = new KeyboardEvent("keydown", { key: "Tab", bubbles: true, cancelable: true });
    b.dispatchEvent(tab);
    expect(onChange.mock.calls.length).toBe(calls);
    expect(tab.defaultPrevented).toBe(false);
  });
});

describe("SwatchPicker / FontSizeSlider 同一套键位", () => {
  it("SwatchPicker：→ 选下一色并搬焦点，← 从首色循环到末色", () => {
    const onChange = vi.fn();
    const names = Object.fromEntries(STICKER_COLOR_KEYS.map((k) => [k, `色-${k}`]));
    render(<SwatchPicker value={STICKER_COLOR_KEYS[0]} onChange={onChange} label="颜色" names={names} />);
    const radios = screen.getAllByRole("radio");
    fireEvent.keyDown(radios[0], { key: "ArrowRight" });
    expect(onChange).toHaveBeenLastCalledWith(STICKER_COLOR_KEYS[1]);
    expect(document.activeElement).toBe(radios[1]);
    fireEvent.keyDown(radios[0], { key: "ArrowLeft" });
    expect(onChange).toHaveBeenLastCalledWith(STICKER_COLOR_KEYS[STICKER_COLOR_KEYS.length - 1]);
    expect(document.activeElement).toBe(radios[radios.length - 1]);
    fireEvent.keyDown(radios[2], { key: "Enter" });
    expect(onChange).toHaveBeenLastCalledWith(STICKER_COLOR_KEYS[2]);
  });

  it("FontSizeSlider：→ 末档循环回首档，End 跳末档", () => {
    const onChange = vi.fn();
    const options = [{ value: 12, label: "小" }, { value: 14, label: "中" }, { value: 16, label: "大" }];
    render(<FontSizeSlider value={16} options={options} onChange={onChange} label="字号" />);
    const big = screen.getByRole("radio", { name: "大" });
    fireEvent.keyDown(big, { key: "ArrowRight" });
    expect(onChange).toHaveBeenLastCalledWith(12);
    expect(document.activeElement).toBe(screen.getByRole("radio", { name: "小" }));
    fireEvent.keyDown(screen.getByRole("radio", { name: "小" }), { key: "End" });
    expect(onChange).toHaveBeenLastCalledWith(16);
  });
});
