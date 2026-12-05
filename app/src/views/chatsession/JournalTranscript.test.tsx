import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render } from "@testing-library/react";
import { journalSampleItems } from "../../test/journalSamples";
import { JournalTranscript } from "./JournalTranscript";
import { zh } from "../../i18n/zh";
import type { JournalItem } from "../../generated/contracts/JournalItem";

afterEach(cleanup);

// 新时间线逐类条目画出来的关键文字与状态（样例见 src/test/journalSamples.ts，每类一条）。
describe("对话会话的新时间线：每类条目都画出来", () => {
  // 过程块运行中也收着（2026-12-04 改）：要看每类条目，先把收着的都点开。
  const renderAll = () => {
    const root = render(<JournalTranscript sessionId={1} items={journalSampleItems("zh")} activity="running" />).container;
    for (let guard = 0; guard < 20; guard += 1) {
      const closed = root.querySelector<HTMLElement>(".turn-fold:not(.is-open) > .turn-fold-head");
      if (!closed) break;
      fireEvent.click(closed);
    }
    return root;
  };

  it("用户的话、回复、思考", () => {
    const root = renderAll();
    expect(root.querySelector('[data-msg-id="u1"]')?.textContent).toContain("登录页的表单校验有问题");
    expect(root.querySelector(".chat-message.is-assistant")?.textContent).toContain("问题出在邮箱规则");
    expect(root.querySelector('.chat-reasoning[data-enter-id="r1"]')?.textContent).toContain(zh.chat.reasoning);
    // 最后一回合在跑：还在写的思考写「思考中」。
    expect(root.querySelector('.chat-reasoning[data-enter-id="r4"]')?.textContent).toContain(zh.chat.reasoningLive);
  });

  it("工具卡：失败、完成、中断、在跑各有状态", () => {
    const root = renderAll();
    const states = [...root.querySelectorAll("[data-state]")].map((el) => el.getAttribute("data-state"));
    expect(states).toEqual(expect.arrayContaining(["done", "error", "interrupted", "running"]));
    expect(root.textContent).toContain("bun test src/LoginForm.test.tsx");
    expect(root.textContent).toContain("phone number regex");
  });

  it("子代理块带结局，计划卡带标题，回合末有改动汇总", () => {
    const root = renderAll();
    expect(root.textContent).toContain("检查其他表单有没有同样的问题");
    expect(root.textContent).toContain(zh.chat.turnChangedFiles(2));
    expect(root.textContent).toContain("注册页校验");
  });

  // 2026-12-05 手机实拍：主回合已停、后台命令还在跑，工具行写着「已中断」。
  it("后台命令：回合停了、会话还活着时工具行是运行中；会话进程没了才是已中断", async () => {
    const { SessionAliveContext } = await import("../chat/toolState");
    const at = Date.now() - 60_000;
    const items: JournalItem[] = [
      { id: "turn:b", ord: 0, seq: 0, turnId: "b", createdAt: at, updatedAt: at + 5, body: { kind: "turn", turnId: "b", state: "completed", startedAt: at, completedAt: at + 5 } },
      { id: "bu", ord: 1, seq: 1, turnId: "b", createdAt: at, updatedAt: at, body: { kind: "message", role: "user", text: "跑个后台命令", state: "completed" } },
      { id: "bt", ord: 2, seq: 2, turnId: "b", createdAt: at + 1, updatedAt: at + 2,
        body: { kind: "tool_call", name: "Bash", toolKind: "run", title: "sleep 180", detail: { kind: "command", command: "sleep 180", description: null },
          output: "Command running in background with ID: bkprcziwu.", state: "running", background: true } },
      { id: "bm", ord: 3, seq: 3, turnId: "b", createdAt: at + 3, updatedAt: at + 3, body: { kind: "message", role: "assistant", text: "起好了", state: "completed" } },
    ];
    const open = (root: HTMLElement) => {
      for (let guard = 0; guard < 20; guard += 1) {
        const closed = root.querySelector<HTMLElement>(".turn-fold:not(.is-open) > .turn-fold-head");
        if (!closed) break;
        fireEvent.click(closed);
      }
      return [...root.querySelectorAll("details.chat-tool[data-state]")].map((el) => el.getAttribute("data-state"));
    };
    const alive = render(<SessionAliveContext.Provider value><JournalTranscript sessionId={1} items={items} activity="idle" /></SessionAliveContext.Provider>).container;
    expect(open(alive)).toEqual(["running"]);
    cleanup();
    const gone = render(<SessionAliveContext.Provider value={false}><JournalTranscript sessionId={1} items={items} activity="idle" /></SessionAliveContext.Provider>).container;
    expect(open(gone)).toEqual(["interrupted"]);
  });

  // redteam-f6-1 指出样例只有「完成」一种子代理结局；四种各来一条，结局标记要各自对上（终端会话同一组件，类名同）。
  it("子代理块：完成、失败、中断、在跑各有结局标记", () => {
    const at = Date.now() - 60_000;
    const agent = (id: string, ord: number, state: string, output?: string): JournalItem => ({
      id, ord, seq: ord, turnId: "s", createdAt: at + ord, updatedAt: at + ord,
      body: { kind: "tool_call", name: "Task", toolKind: "agent", title: `子代理${id}`, input: "{}", ...(output ? { output } : {}), state } as JournalItem["body"],
    });
    const items: JournalItem[] = [
      { id: "turn:s", ord: 0, seq: 0, turnId: "s", createdAt: at, updatedAt: at, body: { kind: "turn", turnId: "s", state: "running", startedAt: at } },
      { id: "su", ord: 1, seq: 1, turnId: "s", createdAt: at, updatedAt: at, body: { kind: "message", role: "user", text: "分头查", state: "completed" } },
      agent("a", 2, "completed", "没问题"), agent("b", 3, "failed", "出错了"), agent("c", 4, "interrupted"), agent("d", 5, "running"),
    ];
    const root = render(<JournalTranscript sessionId={1} items={items} activity="running" />).container;
    const status = (id: string) => root.querySelector(`.chat-subagent[data-enter-id="${id}"] .chat-subagent-status`)?.className;
    expect(status("a")).toContain("is-completed");
    expect(status("b")).toContain("is-failed");
    expect(status("c")).toContain("is-interrupted");
    expect(status("d")).toContain("is-running");
    expect(root.querySelector('.chat-subagent[data-enter-id="d"] .chat-subagent-icon')?.className).toContain("is-running");
  });

  it("提示行：重试、出错卡、中断、压缩、普通提示、读不懂的种类、清空；审批与提问记录", () => {
    const root = renderAll();
    const text = root.textContent ?? "";
    expect(root.querySelector(".chat-meta.is-retry")?.textContent).toContain("overloaded_error");
    expect(root.querySelector(".chat-message.is-turn-error")?.textContent).toContain("API Error: 529 overloaded");
    expect(text).toContain(zh.chat.interrupted);
    expect(text).toContain(zh.chat.compact);
    expect(text).toContain("已切换到 Sonnet 5.5");
    expect(text).toContain("Agent 报了一条新种类的提示");
    expect(text).toContain(zh.chat.chatSlashCleared);
    expect(text).toContain("npm run lint -- --fix");
    expect(text).toContain("src/Signup.tsx");
  });

  it("样例里的每类条目都有登记的行，不出「未登记」占位", () => {
    expect(renderAll().querySelector("[data-row-kind]")).toBeNull();
  });

});
