import { afterEach, describe, expect, it, vi } from "vitest";
import { act, render } from "@testing-library/react";
import { REMOTE_SETTINGS_EVENT } from "../remoteMode";

vi.mock("../api", () => ({ getSettings: vi.fn(async () => ({ pinned_workspaces: [] })) }));

afterEach(() => {
  delete (globalThis as Record<string, unknown>).__MEOWO_REMOTE__;
  document.body.classList.remove("remote-ui");
  vi.resetModules();
});

describe("useSettingsEffect 在远程页跟上设置变化", () => {
  it("手机端收到轮询派发的设置事件就重新 apply（固定工作区后图钉立刻出现）", async () => {
    const { markRemoteUi } = await import("../remoteMode");
    markRemoteUi();
    const { useSettingsEffect } = await import("./useSettings");
    const seen: unknown[] = [];
    function Probe() {
      useSettingsEffect((s) => seen.push(s.pinned_workspaces));
      return null;
    }
    const view = render(<Probe />);
    await act(async () => {});
    act(() => {
      window.dispatchEvent(new CustomEvent(REMOTE_SETTINGS_EVENT, { detail: { pinned_workspaces: ["C:/repo"] } }));
    });
    expect(seen.at(-1)).toEqual(["C:/repo"]);
    view.unmount();
    act(() => {
      window.dispatchEvent(new CustomEvent(REMOTE_SETTINGS_EVENT, { detail: { pinned_workspaces: ["C:/other"] } }));
    });
    expect(seen.at(-1)).toEqual(["C:/repo"]);
  });
});
