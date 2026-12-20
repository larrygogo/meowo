import { describe, expect, it } from "vitest";
import { isolateTauriGlobals } from "./tauriGlobals";

describe("isolateTauriGlobals", () => {
  it("把宿主会注入的两个全局改名，赋值与读取一起改", () => {
    const src = "window.__TAURI_INTERNALS__=window.__TAURI_INTERNALS__??{};window.__TAURI_EVENT_PLUGIN_INTERNALS__.x()";
    expect(isolateTauriGlobals(src)).toBe(
      "window.__MEOWO_REMOTE_INTERNALS__=window.__MEOWO_REMOTE_INTERNALS__??{};window.__MEOWO_REMOTE_EVENT_PLUGIN_INTERNALS__.x()",
    );
  });

  it("Symbol 描述等非 INTERNALS 名字不动", () => {
    expect(isolateTauriGlobals('Symbol.for("__TAURI_TO_IPC_KEY__")')).toBe('Symbol.for("__TAURI_TO_IPC_KEY__")');
  });

  it("改名后在不可写的宿主全局旁边也能赋值（模拟 Tauri 宿主）", () => {
    const g: Record<string, unknown> = {};
    Object.defineProperty(g, "__TAURI_INTERNALS__", { value: {}, writable: false, configurable: false });
    const assign = new Function("window", isolateTauriGlobals("window.__TAURI_INTERNALS__ = { invoke: 1 }; return window.__TAURI_INTERNALS__.invoke;"));
    expect(assign(g)).toBe(1);
    expect(() => new Function("window", '"use strict"; window.__TAURI_INTERNALS__ = {};')(g)).toThrow(TypeError);
  });
});
