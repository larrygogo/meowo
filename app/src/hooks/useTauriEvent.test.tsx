import { act, renderHook } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const tauri = vi.hoisted(() => ({
  listen: vi.fn(),
  callback: undefined as undefined | ((event: unknown) => void),
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: (name: string, callback: (event: unknown) => void) => {
    tauri.callback = callback;
    return tauri.listen(name, callback);
  },
}));

import { useTauriEvent } from "./useTauriEvent";

beforeEach(() => {
  tauri.listen.mockReset();
  tauri.callback = undefined;
});

describe("useTauriEvent", () => {
  it("subscribes once and dispatches to the latest handler", async () => {
    const dispose = vi.fn();
    tauri.listen.mockResolvedValue(dispose);
    const first = vi.fn();
    const second = vi.fn();
    const hook = renderHook(({ handler }) => useTauriEvent<{ value: number }>("tick", handler), {
      initialProps: { handler: first },
    });

    await act(async () => {});
    hook.rerender({ handler: second });
    act(() => tauri.callback?.({ payload: { value: 1 } }));

    expect(tauri.listen).toHaveBeenCalledTimes(1);
    expect(first).not.toHaveBeenCalled();
    expect(second).toHaveBeenCalledWith({ payload: { value: 1 } });
    hook.unmount();
    expect(dispose).toHaveBeenCalledOnce();
  });

  it("disposes a registration that resolves after unmount", async () => {
    let resolve!: (dispose: () => void) => void;
    tauri.listen.mockReturnValue(new Promise<() => void>((done) => {
      resolve = done;
    }));
    const dispose = vi.fn();
    const hook = renderHook(() => useTauriEvent("late", () => {}));

    hook.unmount();
    await act(async () => resolve(dispose));

    expect(dispose).toHaveBeenCalledOnce();
  });

  it("enabled 为 false 时不订阅，翻成 true 才订、翻回 false 注销", async () => {
    const dispose = vi.fn();
    tauri.listen.mockResolvedValue(dispose);
    const hook = renderHook(({ on }) => useTauriEvent("gated", () => {}, on), {
      initialProps: { on: false },
    });
    await act(async () => {});
    expect(tauri.listen).not.toHaveBeenCalled();

    hook.rerender({ on: true });
    await act(async () => {});
    expect(tauri.listen).toHaveBeenCalledTimes(1);

    hook.rerender({ on: false });
    expect(dispose).toHaveBeenCalledOnce();
    hook.unmount();
    expect(dispose).toHaveBeenCalledOnce();
  });

  it("listen 同步抛错（非 Tauri 环境）不会带崩组件", () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => {});
    tauri.listen.mockImplementation(() => {
      throw new Error("no tauri");
    });
    const hook = renderHook(() => useTauriEvent("boom", () => {}));
    expect(error).toHaveBeenCalled();
    hook.unmount();
    error.mockRestore();
  });
});
