import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(() => Promise.resolve(() => {})) }));
vi.mock("../platform", () => ({ isMac: () => false }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));

import { ChatSidebar } from "./ChatSidebar";
import type { LiveSession } from "../api";
import { I18nProvider } from "../i18n";
import { zh } from "../i18n/zh";

const REMOTE_FLAG = "__MEOWO_REMOTE__";

function session(id: number, title: string, status: string, extra: Partial<LiveSession> = {}): LiveSession {
  return {
    session: { id, cc_session_id: `cc-${id}`, status },
    project_name: "meowo",
    task_title: title,
    connected: true,
    pending_review: null,
    cwd: "C:/Users/me/workspace/meowo",
    provider: "claude",
    last_ai_text: null,
    ...extra,
  } as unknown as LiveSession;
}

/// 手机列表卡标题下的「最后一句回复」：清掉 Markdown、不重复状态词、没有回复不出这一行；桌面侧栏不渲染。
describe("侧栏会话行的最后一句回复", () => {
  beforeEach(() => {
    invoke.mockReset();
    localStorage.clear();
    invoke.mockImplementation((command: string) => command === "get_live_sessions_page"
      ? Promise.resolve([
        session(1, "alpha", "running", { last_ai_text: "改完了，**12 个测试**通过。\n\n- 规则收进 `login.ts`" }),
        session(2, "beta", "waiting", { last_ai_text: null }),
        session(3, "gamma", "waiting", { last_ai_text: "```\n```" }),
      ])
      : Promise.resolve());
  });
  afterEach(() => {
    cleanup();
    delete (globalThis as Record<string, unknown>)[REMOTE_FLAG];
  });

  const mount = () => render(
    <I18nProvider initial="zh">
      <ChatSidebar activeId={1} approvalAwaitingIds={new Set()} onSelect={() => {}} onCollapse={() => {}} />
    </I18nProvider>,
  );

  it("手机：显示清洗后的回复，状态词只在右列出现一次", async () => {
    (globalThis as Record<string, unknown>)[REMOTE_FLAG] = true;
    mount();
    const row = await screen.findByRole("button", { name: /alpha/ });
    const reply = row.querySelector(".chat-sidebar-reply");
    expect(reply?.textContent).toBe("改完了，12 个测试通过。 规则收进 login.ts");
    expect(reply?.textContent).not.toContain(zh.vocab.session.running);
    expect(row.querySelector(".chat-sidebar-status")?.textContent).toBe(zh.vocab.session.running);
  });

  it("手机：没有回复或清完为空的会话不出这一行", async () => {
    (globalThis as Record<string, unknown>)[REMOTE_FLAG] = true;
    mount();
    for (const title of ["beta", "gamma"]) {
      const row = await screen.findByRole("button", { name: new RegExp(title) });
      expect(row.querySelector(".chat-sidebar-reply"), title).toBeNull();
    }
  });

  it("桌面：侧栏行不渲染回复", async () => {
    mount();
    const row = await screen.findByRole("button", { name: /alpha/ });
    expect(row.querySelector(".chat-sidebar-reply")).toBeNull();
  });
});
