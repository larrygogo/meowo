import { describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { invoke, eventListeners, queueFallback } from "./chatWindow.harness";
import { ChatWindow } from "./ChatWindow";
import type { Delegation } from "../generated/contracts/Delegation";
import type { DelegationAction } from "../generated/contracts/DelegationAction";
import type { DelegationEvent } from "../generated/contracts/DelegationEvent";
import { descriptors } from "../test/agents";
import { markRemoteUi } from "../remoteMode";

vi.mock("../platform", async (orig) => ({ ...(await orig<typeof import("../platform")>()), isWindows: () => true }));

function record(kind: DelegationEvent["kind"], body: string, extra: Partial<DelegationEvent> = {}): DelegationEvent {
  return { id: kind, dispatchId: "d1", version: 2, body, kind, createdAt: 1710000000000,
    evidence: null, delivery: "acked", claimId: null, targetId: 11, senderId: 12, ...extra };
}

function task(overrides: Partial<Delegation> = {}): Delegation {
  return { runId: "run", taskId: "task", number: 1, parentId: 11, childId: 12, childNativeId: "native", dispatchId: "d1",
    version: 2, generation: 1, goal: "修复表单校验", cwd: "C:/repo", profileId: null, state: "running", canReassign: false,
    provider: "claude", model: "claude-sonnet-4-6", workspaceWrite: false, events: [record("progress", "已定位问题")], ...overrides };
}

function mount(initial: Delegation | null, enabled = true, role?: "read" | "write") {
  let current = initial;
  const action = vi.fn().mockImplementation((a: DelegationAction) => {
    const next: Partial<Record<DelegationAction["kind"], Delegation["state"]>> = { pause: "pausing", stop: "stopping", accept: "accepted" };
    const state = next[a.kind] ?? "running";
    current = task({ state, version: 3 });
    return current;
  });
  const past = task({ provider: initial?.provider, taskId: "past", number: 9, childId: 19, goal: "上一项任务", state: "accepted" });
  const open = (one: Delegation | null) => (one && one.state !== "accepted" ? [one] : []);
  const read = vi.fn().mockImplementation(() => current);
  const clear = vi.fn().mockRejectedValue("delegation/active");
  window.history.replaceState({}, "", "/?sessionId=11");
  invoke.mockImplementation(async (command: string, args: { sessionId?: number; action: DelegationAction }) => {
    const sessionId = args?.sessionId ?? 11;
    if (command === "list_agents" || command === "list_all_agents") return descriptors(["claude", "codex"]);
    if (command === "get_settings") return { delegation_enabled: enabled };
    if (command === "delegation_tasks") return open(await read());
    if (command === "clear_chat_context") return clear(args);
    if (command === "delegation_act") return action(args.action);
    if (command === "delegation_history") return current ? [current, past] : [];
    if (command === "get_chat_history") return {
      coordinator: !!role, coordinatorWrite: role === "write" || undefined,
      sessionId, title: "窗口 " + sessionId, status: "waiting", provider: current?.provider ?? "claude", cwd: "C:/repo",
      supported: true, offset: 1, reset: true, pendingReview: null, connected: true, busySubagents: 0, busyShells: 0,
      ptyManaged: false, chatSession: true, acp: true, journal: true, items: [],
    };
    if (command === "chat_journal_snapshot") return { sessionId, cursor: 1, from: 0, reset: true, items: [
      { id: "u", ord: 1, seq: 1, turnId: "t", createdAt: 0, updatedAt: 0, body: { kind: "message", role: "user", text: "会话内容 " + sessionId, state: "completed" } },
    ] };
    if (command === "pending_interaction") return { approval: null, question: null };
    if (command === "session_launch_selections") return { "meowo.ui": "chat" };
    if (command === "managed_terminal_binding") return null;
    return queueFallback(command);
  });
  render(<ChatWindow />);
  return {
    action, read, clear, update: (next: Delegation) => act(async () => {
      current = next;
      eventListeners.get("delegation-changed")?.({ payload: { parentId: 11, childId: 12 } });
    }),
  };
}

const composer = () => screen.getByRole<HTMLTextAreaElement>("combobox", { name: "发送消息给 Agent" });
const button = (name: string) => screen.getByRole<HTMLButtonElement>("button", { name });
const click = (name: string) => fireEvent.click(button(name));
const trigger = async () => (await waitFor(() => {
  const found = document.querySelector<HTMLButtonElement>(".delegation-trigger");
  if (!found) throw new Error("还没有任务条");
  return found;
}));
/** 从任务条打开右侧面板，再点进那件任务。已经在看就不动。 */
const open = async (id = "task") => {
  const bar = await trigger();
  if (bar.getAttribute("aria-pressed") !== "true") fireEvent.click(bar);
  await waitFor(() => expect(document.querySelector(".tasks-panel")).toBeTruthy());
  const row = document.querySelector(`[data-task="${id}"]`);
  if (row) fireEvent.click(row);
  await waitFor(() => expect(document.querySelector(".task-detail")).toBeTruthy());
};
const menu = (name: string) => {
  click("更多操作");
  fireEvent.click(screen.getByRole("menuitem", { name }));
};
const offers = (name: string) => {
  click("更多操作");
  const found = screen.queryByRole("menuitem", { name }) !== null;
  click("更多操作");
  return found;
};
const showRecord = () => menu("记录");
const type = (name: string, text: string) => fireEvent.change(screen.getByRole("textbox", { name }), { target: { value: text } });
const field = (name = "补充要求") => screen.getByRole<HTMLTextAreaElement>("textbox", { name });

describe("委派中的补充草稿和恢复", () => {
  it.each(["claude", "codex"])("%s 账号变更时收起面板仍说明自动恢复，切回后去掉提示", async (provider) => {
    const pending = task({ provider, profileId: "private-account-id",
      events: [record("progress", "已定位问题", { delivery: "pending" })] });
    const blocked = { ...pending, deliveryBlocked: "delegation/profile" };
    const { read, action, update } = mount(blocked);
    const hint = "当前账号与任务不符。切回原账号后，更新会在会话空闲时自动发送。";
    expect(await screen.findByText(hint)).toBeTruthy();
    expect(screen.queryByText(/private-account-id|delegation\/profile/)).toBeNull();
    expect(screen.queryByRole("button", { name: "停止" })).toBeNull();
    await open();
    // 面板里操作这件任务的地方也说明原因。
    expect(screen.getAllByText(hint)).toHaveLength(2);
    type("补充要求", "保留这条草稿");
    read.mockClear();
    read.mockReturnValueOnce(pending);
    const change = (payload: string) => act(async () => {
      eventListeners.get("active-profile-changed")?.({ payload });
    });
    await change(provider === "codex" ? "claude" : "codex");
    expect(read).not.toHaveBeenCalled();
    await change(provider);
    expect(read).toHaveBeenCalledTimes(1);
    expect(screen.queryByText(hint)).toBeNull();
    expect(field().value).toBe("保留这条草稿");
    await update(blocked);
    expect(screen.getAllByText(hint)).toHaveLength(2);
    await update(task({ provider }));
    expect(screen.queryByText(hint)).toBeNull();
    expect(action).not.toHaveBeenCalled();
  });

  it("快速变更状态和版本保留输入焦点与原文，返回列表、看记录、收起面板和切到子会话也不丢失", async () => {
    const { update, action } = mount(task());
    await open();
    const note = "仅保留编号，不要处理金额。";
    field().focus();
    type("补充要求", note);
    await update(task({ state: "idle" }));
    await update(task({ state: "waiting", version: 3 }));
    expect(document.activeElement).toBe(field("答复"));
    expect(field("答复").value).toBe(note);
    click("返回子任务列表");
    await open();
    expect(field("答复").value).toBe(note);
    showRecord();
    menu("对话");
    expect(field("答复").value).toBe(note);
    fireEvent.click(await trigger());
    expect(document.querySelector(".tasks-panel")).toBeNull();
    await open();
    expect(field("答复").value).toBe(note);
    menu("打开完整会话");
    await screen.findByText("会话内容 12");
    await screen.findByRole("button", { name: "返回主会话" });
    expect(screen.queryByDisplayValue(note)).toBeNull();
    expect(screen.queryByRole("button", { name: "发送答复" })).toBeNull();
    click("返回主会话");
    await screen.findByText("会话内容 11");
    await open();
    expect(field("答复").value).toBe(note);
    await update(task({ state: "submitted", version: 4 }));
    expect(field("修改要求").value).toBe(note);
    expect(document.querySelector(".task-head [role=status]")?.textContent).toBe("已交付");
    expect(screen.queryByText("待验收")).toBeNull();
    expect(button("验收").disabled).toBe(true);
    expect(action).not.toHaveBeenCalled();
    click("退回修改");
    await waitFor(() => expect(field().value).toBe(""));
    expect(action).toHaveBeenCalledWith(expect.objectContaining({ kind: "revise", version: 4, body: note }));
  });

  it("发送中可继续编辑，旧操作完成只清理实际发送的那次输入", async () => {
    const { action, update } = mount(task());
    await open();
    let resolve!: (d: Delegation) => void;
    action.mockReturnValueOnce(new Promise<Delegation>((done) => { resolve = done; }));
    type("补充要求", "只读");
    click("发送补充");
    expect(field().readOnly).toBe(false);
    await update(task({ version: 3 }));
    type("补充要求", "追加");
    type("补充要求", "只读");
    fireEvent.keyDown(field(), { key: "Enter", ctrlKey: true });
    expect(action).toHaveBeenCalledTimes(1);
    await act(async () => resolve(task({ version: 3 })));
    expect(field().value).toBe("只读");
    click("发送补充");
    await waitFor(() => expect(field().value).toBe(""));
    expect(action).toHaveBeenCalledTimes(2);
    expect(action.mock.calls[1][0].version).toBe(3);
  });

  it("切到子会话再回来，处理中不能重复发送，稍后的成功确认仍清理对应草稿", async () => {
    const { action, read } = mount(task());
    await open();
    let resolve!: (d: Delegation) => void;
    action.mockReturnValueOnce(new Promise<Delegation>((done) => { resolve = done; }));
    type("补充要求", "只读分析");
    click("发送补充");
    menu("打开完整会话");
    await screen.findByRole("button", { name: "返回主会话" });
    fireEvent.click(await screen.findByRole("button", { name: "返回主会话" }));
    await screen.findByText("会话内容 11");
    await open();
    expect(field().value).toBe("只读分析");
    click("发送补充");
    expect(action).toHaveBeenCalledTimes(1);
    read.mockReturnValue(task({ version: 3 }));
    await act(async () => resolve(task({ version: 3 })));
    expect(field().value).toBe("");
    type("补充要求", "以今天的日期为准");
    click("发送补充");
    await waitFor(() => expect(action.mock.calls[1][0].version).toBe(3));
  });

  it("切换任务时旧草稿、旧失败提示与旧确认均不串入新任务", async () => {
    const { action, update } = mount(task());
    await open();
    let reject!: (reason: string) => void;
    action.mockReturnValueOnce(new Promise<Delegation>((_, fail) => { reject = fail; }));
    type("补充要求", "旧任务限制");
    click("发送补充");
    await update(task({ taskId: "other", dispatchId: "d2" }));
    await open("other");
    expect(field().value).toBe("");
    type("补充要求", "新任务");
    await act(async () => reject("delegation/conflict"));
    expect(field().value).toBe("新任务");
    expect(screen.queryByRole("alert")).toBeNull();
    menu("停止");
    await update(task({ taskId: "other", dispatchId: "d3", version: 3 }));
    expect(screen.queryByRole("button", { name: "确认停止" })).toBeNull();
    expect(field().value).toBe("新任务");
  });

  it.each(["delegation/profile", "delegation/resume_failed"])("暂停期间的草稿在继续失败和重试后保留（%s）", async (reason) => {
    const { update, action } = mount(task());
    await open();
    type("补充要求", "先核对日期");
    menu("暂停");
    await screen.findAllByText("正在暂停");
    await update(task({ state: "paused" }));
    action.mockRejectedValueOnce(reason);
    click("继续");
    expect((await screen.findByRole("alert")).textContent).toContain("重试");
    click("刷新子任务");
    await act(async () => {});
    expect(screen.getAllByText("已暂停").length).toBeGreaterThan(0);
    expect(screen.getByRole("alert").textContent).toContain("重试");
    click("继续");
    await waitFor(() => expect(offers("暂停")).toBe(true));
    expect(action.mock.calls[1][0]).toEqual(action.mock.calls[2][0]);
    expect(screen.queryByRole("alert")).toBeNull();
    expect(field().value).toBe("先核对日期");
  });

  it("单条或累计过长都明确阻止发送，保留未截断的内容供修改", async () => {
    const { action, update } = mount(task());
    await open();
    expect(field().maxLength).toBe(-1);
    const long = "甲".repeat(16385);
    type("补充要求", long);
    expect(screen.getByRole("alert").textContent).toContain("16384");
    expect(button("发送补充").disabled).toBe(true);
    fireEvent.keyDown(field(), { key: "Enter", ctrlKey: true });
    expect(action).not.toHaveBeenCalled();
    expect(field().value).toBe(long);
    type("补充要求", "𠀀".repeat(16384));
    expect(button("发送补充").disabled).toBe(false);
    action.mockRejectedValueOnce("delegation/context_limit");
    type("补充要求", "限制");
    click("发送补充");
    expect((await screen.findByRole("alert")).textContent).toContain("未发送");
    await update(task({ state: "idle" }));
    expect(field().value).toBe("限制");
    menu("停止");
    click("取消");
    expect(field().value).toBe("限制");
  });

  it.each(["read", "write"] as const)("旧版协调会话也没有手动发起或提权入口（%s）", async (role) => {
    mount(task({ state: "stopped", canReassign: true, workspaceWrite: true }), true, role);
    await open();
    expect(screen.getByText("旧版协调会话")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /再委派|允许写入工作区/ })).toBeNull();
  });

  it("普通主会话 /clear 被宿主拒绝时说明处理方法，保留命令和委派", async () => {
    const { clear } = mount(task(), false);
    await screen.findByText("会话内容 11");
    const input = screen.getByRole<HTMLTextAreaElement>("combobox", { name: "发送消息给 Agent" });
    fireEvent.change(input, { target: { value: "/clear " } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(clear).toHaveBeenCalledTimes(1));
    expect(await screen.findByText(/委派.*结束/)).toBeDefined();
    expect(input.value.trim()).toBe("/clear");
    await open();
    showRecord();
    expect(screen.getByText("已定位问题")).toBeDefined();
  });
});

describe("对话页的独立委派区", () => {
  it("系统事件翻译原因，子会话用户补充保留相同的原文", async () => {
    mount(task({ events: [
      record("answer", "delegation/no_submission", { senderId: 12, targetId: 12 }),
      record("idle", "delegation/no_submission"),
      record("failure", "delegation/turn_failed"),
    ] }));
    await open();
    showRecord();
    expect(screen.getByText("子会话中的补充")).toBeDefined();
    expect(screen.getAllByText("delegation/no_submission")).toHaveLength(1);
    expect(screen.getByText(/本轮结束，子会话尚未提交成果/)).toBeDefined();
    expect(screen.getByText(/本轮执行失败。请查看子会话/)).toBeDefined();
  });
  it("空会话只有普通输入框，无需开关、表单或能力探测", async () => {
    const { read } = mount(null);
    await screen.findByText("会话内容 11");
    await waitFor(() => expect(read).toHaveBeenCalled());
    expect(screen.getByRole("combobox", { name: "发送消息给 Agent" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: /委派任务|允许写入工作区|开始委派/ })).toBeNull();
    expect(document.querySelector(".delegation-dock")).toBeNull();
    expect(invoke.mock.calls.some(([cmd]) => /delegation_(start|capabilities)/.test(cmd))).toBe(false);
  });

  it.each([["claude", "Claude Code", "claude-sonnet-4-6"], ["codex", "Codex", "gpt-5.4"]])(
    "%s 不受旧开关影响，显示已绑定的实际模型与权限", async (provider, name, model) => {
      const { update } = mount(null, false);
      await screen.findByText("会话内容 11");
      await update(task({ provider, model }));
      await open();
      showRecord();
      expect(screen.getByText(`#1 · ${name} · ${model} · 只读`)).toBeTruthy();
    },
  );

  it("未记录模型的暂停任务先提示可用的操作，不能恢复或催用户发消息", async () => {
    const { action } = mount(task({ provider: "codex", model: null, state: "paused" }));
    await open();
    expect(screen.getByText(/旧任务未记录模型.*查看记录.*停止任务/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "继续" })).toBeNull();
    menu("停止");
    click("确认停止");
    await waitFor(() => expect(action).toHaveBeenCalledWith(expect.objectContaining({ kind: "stop" })));
  });

  it("历史任务缺少模型，仍可查看但不能借用新模型重派", async () => {
    mount(task({ provider: "codex", model: null, state: "stopped", canReassign: true }));
    await open();
    showRecord();
    expect(screen.getByText(/未记录模型/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "重新安排" })).toBeNull();
  });

  it("手机上从输入框上方进到整页，操作和电脑一样", async () => {
    markRemoteUi();
    const { action } = mount(task({ state: "waiting", events: [record("question", "是否支持旧版？")] }));
    await screen.findByText("会话内容 11");
    expect(document.querySelector(".delegation-dock")).toBeNull();
    fireEvent.click(await screen.findByRole("button", { name: /^子任务.*1 个待处理/ }));
    type("答复", "保留旧版");
    click("发送答复");
    await waitFor(() => expect(action).toHaveBeenCalledWith(expect.objectContaining({ dispatchId: "d1", kind: "answer", body: "保留旧版" })));
    fireEvent.click(document.querySelector<HTMLElement>('[data-task="task"]')!);
    menu("停止");
    click("确认停止");
    await waitFor(() => expect(action).toHaveBeenCalledWith(expect.objectContaining({ kind: "stop" })));
  });

  it.each([false, true])("已有任务才展示实际权限，查看后能回原会话（写入 %s）", async (write) => {
    mount(task({ workspaceWrite: write }));
    await open();
    showRecord();
    expect(screen.getByText(write ? /可写入工作区/ : /只读/)).toBeTruthy();
    menu("打开完整会话");
    await screen.findByText("会话内容 12");
    expect(screen.queryByRole("button", { name: "委派任务" })).toBeNull();
    fireEvent.click(await screen.findByRole("button", { name: "返回主会话" }));
    await screen.findByText("会话内容 11");
    expect(invoke.mock.calls.some(([cmd]) => cmd === "delegation_start")).toBe(false);
  });

  it("旧设置不阻断处理既有任务，答复绑定当前指派和版本，报错后可按原编号重试", async () => {
    const { action, update } = mount(task({ state: "waiting", events: [record("question", "是否支持旧版？")] }), false);
    action.mockRejectedValueOnce("delegation/unavailable");
    await open();
    // 问题就在答复框上方，不用切到记录。
    expect(document.querySelector(".task-foot .task-say")?.textContent).toBe("是否支持旧版？");
    type("答复", "保留旧版");
    click("发送答复");
    await screen.findByRole("alert");
    expect(action).toHaveBeenCalledWith(expect.objectContaining({ dispatchId: "d1", version: 2, kind: "answer", body: "保留旧版", evidence: null }));
    click("发送答复");
    await waitFor(() => expect(action).toHaveBeenCalledTimes(2));
    expect(action.mock.calls[1][0].id).toBe(action.mock.calls[0][0].id);
  });

  it("进度、补充、两次交付和退回都有记录，历史可回看，也可主动验收", async () => {
    const { action, update } = mount(task());
    await open();
    showRecord();
    expect(screen.getByText("已定位问题")).toBeTruthy();
    type("补充要求", "加上边界测试");
    click("发送补充");
    await waitFor(() => expect(action).toHaveBeenCalledWith(expect.objectContaining({ kind: "answer" })));
    const v1 = record("result", "第一版", { evidence: "v1.log" });
    await update(task({ state: "submitted", version: 3, events: [v1] }));
    type("修改要求", "补测试");
    click("退回修改");
    await waitFor(() => expect(action).toHaveBeenCalledWith(expect.objectContaining({ kind: "revise", version: 3, body: "补测试" })));
    const v2 = record("result", "第二版", { id: "v2", version: 4, evidence: "v2.log", delivery: "claimed" });
    await update(task({ state: "submitted", version: 4, events: [v1, record("revise", "补测试"), v2] }));
    expect(screen.getByText("v1.log")).toBeTruthy();
    expect(screen.getByText("v2.log")).toBeTruthy();
    expect(screen.getByText("未确认送达")).toBeTruthy();
    click("验收");
    await waitFor(() => expect(action).toHaveBeenCalledWith(expect.objectContaining({ kind: "accept", version: 4 })));
    await waitFor(() => expect(document.querySelector(".task-head [role=status]")?.textContent).toBe("已验收"));
    click("返回对话");
    click("返回子任务列表");
    // 全部结束时历史直接展开。
    expect(await screen.findByText("上一项任务")).toBeTruthy();
  });

  it("暂停和停止先等确认，停止后重新安排只写进输入框，由用户发送", async () => {
    const { update, action } = mount(task());
    await open();
    menu("暂停");
    await screen.findAllByText("正在暂停");
    expect(screen.queryByRole("button", { name: "继续" })).toBeNull();
    await update(task({ state: "paused" }));
    click("继续");
    await waitFor(() => expect(offers("暂停")).toBe(true));
    menu("停止");
    click("确认停止");
    await screen.findAllByText("正在停止");
    expect(screen.queryByRole("button", { name: "重新安排" })).toBeNull();
    await update(task({ state: "stopped", canReassign: true, workspaceWrite: true }));
    const calls = action.mock.calls.length;
    click("重新安排");
    await waitFor(() => expect(composer().value).toContain("请重新安排子任务 #1（修复表单校验）。"));
    expect(action).toHaveBeenCalledTimes(calls);
    expect(invoke.mock.calls.some(([cmd]) => /send|prompt_enqueue/.test(cmd))).toBe(false);
  });

  it("主会话核对成果不冒充用户验收，任务条说明都已结束", async () => {
    const { update, action } = mount(task({ state: "submitted" }));
    await open();
    showRecord();
    const done = record("complete", "已核对输出行数", { senderId: 11, targetId: null });
    await update(task({ state: "accepted", events: [done] }));
    expect(screen.getByText("已核对输出行数")).toBeTruthy();
    expect(screen.getByText("主会话已核对")).toBeTruthy();
    expect(screen.queryByText(/验收/)).toBeNull();
    expect(document.querySelector(".task-head [role=status]")?.textContent).toBe("已完成");
    expect((await trigger()).textContent).toContain("都已结束");
    expect(action).not.toHaveBeenCalled();
  });

  it("过时读取不盖过新状态", async () => {
    const { read, update } = mount(task());
    await open();
    let resolve!: (d: Delegation) => void;
    read.mockReturnValueOnce(new Promise<Delegation>((done) => { resolve = done; }));
    await update(task());
    await update(task({ state: "waiting", events: [record("question", "新问题")] }));
    await act(async () => resolve(task()));
    expect(screen.getByText("新问题")).toBeTruthy();
  });
});
