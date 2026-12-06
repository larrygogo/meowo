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
        // 第一轮还没跑完：last_ai_text 要等回合结束才落库，只有你发的话。
        session(4, "delta", "running", { last_ai_text: null, last_user_text: "顺便把子任务的展示也看看" }),
        session(5, "epsilon", "running", { last_ai_text: null, last_user_text: "epsilon" }),
        // 回合中途：落库的还是上一轮的话，transcript 现扫的 preview 已经是这一轮刚说的。
        session(6, "zeta", "running", { last_ai_text: "上一轮的结论", preview: "正在拍改前截图" }),
        // 不在跑：以落库的整句为准；落库缺失时用 preview。
        session(7, "eta", "waiting", { last_ai_text: "整轮最后一句", preview: "截断的扫描结果" }),
        session(8, "theta", "waiting", { last_ai_text: null, preview: "只有扫描结果" }),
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

  it("手机：显示清洗后的回复；运行中只靠圆点，不写状态词（不再挤标题）", async () => {
    (globalThis as Record<string, unknown>)[REMOTE_FLAG] = true;
    mount();
    const row = await screen.findByRole("button", { name: /alpha/ });
    const reply = row.querySelector(".chat-sidebar-reply");
    expect(reply?.textContent).toBe("改完了，12 个测试通过。规则收进 login.ts");
    expect(row.textContent).not.toContain(zh.vocab.session.running);
    expect(row.querySelector(".chat-sidebar-status")).toBeNull();
  });

  it("手机：没有回复或清完为空的会话不出这一行", async () => {
    (globalThis as Record<string, unknown>)[REMOTE_FLAG] = true;
    mount();
    for (const title of ["beta", "gamma"]) {
      const row = await screen.findByRole("button", { name: new RegExp(title) });
      // 列表固定分组后状态（如「等待输入」）挂在这一行行首；没有回复时只剩状态，不出回复文字。
      const reply = row.querySelector(".chat-sidebar-reply");
      expect(reply?.textContent ?? "", title).toBe(reply?.querySelector(".chat-sidebar-reply-status")?.textContent ?? "");
    }
  });

  it("手机：还没有 AI 回复时退回你发的最后一句，和标题一样也显示（第一轮标题就取自它）", async () => {
    (globalThis as Record<string, unknown>)[REMOTE_FLAG] = true;
    mount();
    const delta = await screen.findByRole("button", { name: /delta/ });
    expect(delta.querySelector(".chat-sidebar-reply")?.textContent).toBe("你：顺便把子任务的展示也看看");
    const epsilon = await screen.findByRole("button", { name: /epsilon/ });
    expect(epsilon.querySelector(".chat-sidebar-reply")?.textContent).toBe("你：epsilon");
  });

  it("手机：运行中先显示 transcript 里 AI 刚说的话，不在跑的以落库的整句为准", async () => {
    (globalThis as Record<string, unknown>)[REMOTE_FLAG] = true;
    mount();
    const cases: [string, string][] = [["zeta", "正在拍改前截图"], ["eta", "整轮最后一句"], ["theta", "只有扫描结果"]];
    for (const [title, text] of cases) {
      const row = await screen.findByRole("button", { name: new RegExp(`(^|[^a-z])${title}`) });
      // 等待中的行前面带「等待输入 · 」，只核对回复本身。
      expect(row.querySelector(".chat-sidebar-reply")?.textContent, title).toMatch(new RegExp(`${text}$`));
    }
  });

  it("桌面：侧栏行不渲染回复", async () => {
    mount();
    const row = await screen.findByRole("button", { name: /alpha/ });
    expect(row.querySelector(".chat-sidebar-reply")).toBeNull();
  });
});
