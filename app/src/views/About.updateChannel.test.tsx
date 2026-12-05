import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";

// 关于页的「接收试用版」开关与「回到正式版」入口（docs/releasing.md 更新通道一节）。
const env = vi.hoisted(() => ({ version: "0.8.8", channel: null as string | null, invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: env.invoke }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({ label: "settings", close: () => Promise.resolve() }) }));
vi.mock("@tauri-apps/api/app", () => ({ getVersion: () => Promise.resolve(env.version) }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(() => Promise.resolve(() => {})) }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ save: vi.fn() }));

import { AboutSection } from "./About";
import { SETTINGS_DEFAULTS } from "./settings/state";
import { zh } from "../i18n/zh";

function setup(version: string, channel: string | null) {
  env.version = version;
  env.channel = channel;
  env.invoke.mockImplementation((cmd: string) =>
    Promise.resolve(cmd === "get_settings" ? { ...SETTINGS_DEFAULTS, update_channel: env.channel } : null));
  render(<AboutSection status="latest" newVersion={null} />);
}

afterEach(() => { cleanup(); env.invoke.mockReset(); });

describe("更新通道", () => {
  it("正式版没设过：开关关着，没有回到正式版；打开即存 beta", async () => {
    setup("0.8.8", null);
    const sw = await screen.findByRole("switch", { name: zh.about.betaChannel });
    expect(sw.getAttribute("aria-checked")).toBe("false");
    expect(screen.queryByRole("button", { name: zh.about.rollback })).toBeNull();
    fireEvent.click(sw);
    await waitFor(() => {
      const call = env.invoke.mock.calls.find(([c]) => c === "set_settings");
      expect(call?.[1].settings.update_channel).toBe("beta");
    });
  });

  it("试用版没设过：默认算接收试用版", async () => {
    setup("0.9.0-beta.2", null);
    const sw = await screen.findByRole("switch", { name: zh.about.betaChannel });
    expect(sw.getAttribute("aria-checked")).toBe("true");
    expect(screen.queryByRole("button", { name: zh.about.rollback })).toBeNull();
  });

  it("试用版选了正式通道：给出回到正式版，点了进入回退模式", async () => {
    setup("0.9.0-beta.2", "stable");
    const btn = await screen.findByRole("button", { name: zh.about.rollback });
    expect(screen.getByText(zh.about.rollbackDesc)).toBeTruthy();
    fireEvent.click(btn);
    await waitFor(() => expect(env.invoke).toHaveBeenCalledWith("open_stable_rollback"));
  });
});
