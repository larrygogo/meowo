import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AgentDescriptor } from "../../api";
import { DelegationEditors } from "./DelegationEditors";
import { TaskDetail } from "./TaskDetail";
import { sampleTask, sampleTasks } from "./taskSamples";

const invoke = vi.hoisted(() => vi.fn());
const openDialog = vi.hoisted(() => vi.fn());

vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: openDialog }));

const claudeAgent: AgentDescriptor = {
  id: "claude",
  display_name: "Claude Code",
  command: "claude",
  available: true,
  is_custom: false,
  launch_options: [
    {
      id: "permission",
      label: "权限",
      group: null,
      switch: "server",
      choices: [
        { id: "default", label: "default", args: [], desc: "claude.permission.default", server: "{\"mode\":\"default\"}", risk: false, traits: { edits: "always", commands: "always", plan_only: false } },
        { id: "acceptEdits", label: "acceptEdits", args: [], desc: "claude.permission.acceptEdits", server: "{\"mode\":\"acceptEdits\"}", risk: false, traits: { edits: "never", commands: "always", plan_only: false } },
        { id: "auto", label: "auto", args: [], desc: "claude.permission.auto", server: "{\"mode\":\"auto\"}", risk: false, traits: { edits: "risky", commands: "risky", plan_only: false } },
        { id: "bypassPermissions", label: "bypassPermissions", args: [], desc: "claude.permission.bypassPermissions", server: "{\"mode\":\"bypassPermissions\"}", risk: true, traits: { edits: "never", commands: "never", plan_only: false } },
        { id: "own", label: "own", args: [], desc: "claude.permission.own", server: null, risk: false, traits: null },
      ],
    },
    {
      id: "work",
      label: "工作模式",
      group: null,
      switch: "server",
      choices: [
        { id: "default", label: "default", args: [], desc: null, server: null, risk: false, traits: { edits: "inherit", commands: "inherit", plan_only: false } },
        { id: "plan", label: "plan", args: [], desc: null, server: null, risk: false, traits: { edits: "always", commands: "always", plan_only: true } },
      ],
    },
  ],
} as unknown as AgentDescriptor;

const codexAgent: AgentDescriptor = {
  id: "codex",
  display_name: "Codex",
  command: "codex",
  available: true,
  is_custom: false,
  launch_options: [
    {
      id: "approval",
      label: "权限",
      group: null,
      switch: "server",
      choices: [
        { id: "default", label: "default", args: [], desc: "codex.approval.default", server: null, risk: false, traits: null },
        { id: "readOnly", label: "readOnly", args: [], desc: "codex.approval.readOnly", server: "{\"approval\":\"on-request\",\"sandbox\":\"read-only\"}", risk: false, traits: { edits: "always", commands: "risky", plan_only: false } },
        { id: "ask", label: "ask", args: [], desc: "codex.approval.ask", server: "{\"approval\":\"on-request\",\"sandbox\":\"workspace-write\"}", risk: false, traits: { edits: "always", commands: "always", plan_only: false } },
        { id: "approveForMe", label: "approveForMe", args: [], desc: "codex.approval.approveForMe", server: "{\"approval\":\"on-request\",\"sandbox\":\"workspace-write\",\"approvalsReviewer\":\"auto_review\"}", risk: false, traits: { edits: "risky", commands: "risky", plan_only: false } },
        { id: "yolo", label: "yolo", args: [], desc: "codex.approval.yolo", server: "{\"approval\":\"never\",\"sandbox\":\"danger-full-access\"}", risk: true, traits: { edits: "never", commands: "never", plan_only: false } },
      ],
    },
  ],
} as unknown as AgentDescriptor;

function mockBackend(provider: "claude" | "codex") {
  invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
    if (cmd === "agent_chat_ui") {
      return {
        model_select_command: "/model",
        model_menu_command: null,
        model_presets: provider === "claude"
          ? [{ id: "claude-sonnet-5-6", label: "Sonnet" }, { id: "claude-opus-5-6", label: "Opus" }]
          : [{ id: "gpt-5.4", label: "GPT-5.4" }, { id: "gpt-5.4-mini", label: "GPT-5.4 Mini" }],
        mode_controls: [],
        version: "1.0.0",
      };
    }
    if (cmd === "agent_models") return [];
    if (cmd === "agent_model_catalog") {
      return provider === "claude"
        ? [
          { id: "claude-sonnet-5-6", label: "Sonnet", efforts: ["low", "high"], relay: false },
          { id: "claude-opus-5-6", label: "Opus", efforts: ["low", "high"], relay: false },
        ]
        : [
          { id: "gpt-5.4", label: "GPT-5.4", efforts: ["low", "medium", "high"], relay: false },
          { id: "gpt-5.4-mini", label: "GPT-5.4 Mini", efforts: ["low", "high"], relay: false },
        ];
    }
    if (cmd === "get_chat_history") {
      return {
        sessionId: args?.sessionId ?? 101,
        offset: 0,
        journal: false,
        connected: true,
        acp: false,
        items: [],
        hasMore: false,
        cwd: "C:/repo",
      };
    }
    if (cmd === "delegation_update_settings") {
      return sampleTask(1, { provider });
    }
    if (cmd === "delegation_act") {
      return sampleTask(1, { provider });
    }
    return null;
  });
}

beforeEach(() => {
  invoke.mockReset();
  openDialog.mockReset();
});

afterEach(() => {
  cleanup();
});

describe("TaskComposer", () => {
  it("renders Claude permission tiers without plan mode or own, and updates settings", async () => {
    mockBackend("claude");
    const task = sampleTask(1, { provider: "claude", workspaceWrite: false });
    render(
      <DelegationEditors>
        <TaskDetail
          task={task}
          tasks={sampleTasks([task], [], { agents: [claudeAgent] })}
          onBack={() => {}}
          onReassign={null}
        />
      </DelegationEditors>,
    );
    const modeBtn = await screen.findByRole("button", { name: /切换模式: 只读/ });
    fireEvent.click(modeBtn);
    const items = screen.getAllByRole("menuitem").map((el) => el.textContent ?? "");
    expect(items.some((text) => text.includes("只读"))).toBe(true);
    expect(items.some((text) => text.includes("请求批准"))).toBe(true);
    expect(items.some((text) => text.includes("接受编辑"))).toBe(true);
    expect(items.some((text) => text.includes("替我批准"))).toBe(true);
    expect(items.some((text) => text.includes("完全访问"))).toBe(true);
    expect(items.some((text) => text.includes("计划"))).toBe(false);
    expect(items.some((text) => text.includes("own"))).toBe(false);

    fireEvent.click(screen.getByRole("menuitem", { name: /接受编辑/ }));
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith("delegation_update_settings", {
        sessionId: 11,
        update: { dispatchId: "d1", permissionMode: "acceptEdits" },
      });
    });
  });

  it("switches Codex model and effort via delegation_update_settings", async () => {
    mockBackend("codex");
    const task = sampleTask(1, {
      provider: "codex",
      model: "gpt-5.4",
      workspaceWrite: true,
      effort: "low",
    });
    render(
      <DelegationEditors>
        <TaskDetail
          task={task}
          tasks={sampleTasks([task], [], { agents: [codexAgent] })}
          onBack={() => {}}
          onReassign={null}
        />
      </DelegationEditors>,
    );
    const modelBtn = await screen.findByRole("button", { name: "切换模型" });
    await waitFor(() => expect(modelBtn.hasAttribute("disabled")).toBe(false));
    fireEvent.click(modelBtn);
    fireEvent.click(await screen.findByRole("radio", { name: "High" }));
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith("delegation_update_settings", {
        sessionId: 11,
        update: { dispatchId: "d1", effort: "high" },
      });
    });

    // 切换思考档后菜单保持打开，可直接继续选择模型
    fireEvent.click(await screen.findByRole("menuitem", { name: /GPT-5.4 Mini/ }));
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith("delegation_update_settings", {
        sessionId: 11,
        update: { dispatchId: "d1", model: "gpt-5.4-mini" },
      });
    });
  });

  it("supports attachment-only sending and two-click composer stop button", async () => {
    mockBackend("claude");
    openDialog.mockResolvedValue(["C:/repo/notes.md"]);
    const task = sampleTask(1, { state: "running", provider: "claude" });
    render(
      <DelegationEditors>
        <TaskDetail
          task={task}
          tasks={sampleTasks([task], [], { agents: [claudeAgent] })}
          onBack={() => {}}
          onReassign={null}
        />
      </DelegationEditors>,
    );
    // 空草稿 + 可停止时主圆钮是停止，保留二次点击确认
    const stopBtn = screen.getByRole("button", { name: "停止" });
    expect(stopBtn.className).toContain("chat-send-button");
    expect(stopBtn.className).toContain("is-stop");
    fireEvent.click(stopBtn);
    expect(screen.getByRole("button", { name: "停止「任务1」" }).getAttribute("data-armed")).toBe("true");

    // 添加文件附件后可直接无文字发送
    fireEvent.click(screen.getByRole("button", { name: "添加图片或文件" }));
    await screen.findByText("notes.md");
    const sendBtn = screen.getByRole("button", { name: "发送补充" });
    fireEvent.click(sendBtn);
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith(
        "delegation_act",
        expect.objectContaining({
          sessionId: 11,
          action: expect.objectContaining({
            dispatchId: "d1",
            kind: "answer",
            body: "",
            attachments: ["C:/repo/notes.md"],
          }),
        }),
      );
    });
  });
});
