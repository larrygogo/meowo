import { describe, expect, it } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { invoke } from "./chatWindow.harness";
import { ChatWindow } from "./ChatWindow";
import { chatUi } from "../test/agents";

const astra = { id: "gpt-6.3-astra", label: "GPT-6.3-Astra", efforts: ["medium", "high", "xhigh"], default_effort: "medium" };

function mount(history: Record<string, unknown>, selections: Record<string, string> = {}, catalog = [astra]) {
  const sessionId = 8456;
  window.history.replaceState({}, "", "/?sessionId=8456");
  invoke.mockImplementation((command: string) => {
    if (command === "get_chat_history") return Promise.resolve({
      sessionId, title: "对话", status: "ended", provider: "codex", cwd: "C:/repo", supported: true,
      offset: 0, reset: false, pendingReview: null, connected: false, items: [], ptyManaged: false,
      chatSession: true, acp: false, journal: true, ...history,
    });
    if (command === "chat_journal_snapshot") return Promise.resolve({ sessionId, cursor: 0, from: 0, items: [], reset: true });
    if (command === "agent_chat_ui") return Promise.resolve(chatUi("codex"));
    if (command === "agent_model_catalog") return Promise.resolve(catalog);
    if (command === "session_launch_selections") return Promise.resolve({ "meowo.ui": "chat", ...selections });
    if (command === "pending_interaction") return Promise.resolve({ approval: null, question: null });
    if (command.startsWith("prompt_queue_")) return Promise.resolve([]);
    return Promise.resolve();
  });
  render(<ChatWindow />);
}

const button = () => screen.getByRole("button", { name: "切换模型" });

describe("Codex 对话的模型和思考深度", () => {
  it("进程已结束时用目录里的显示名和最后一轮的实际档位，菜单选中同一档", async () => {
    mount({ model: astra.id, effort: "xhigh", ptyManaged: true }, { model: astra.id });
    await waitFor(() => expect(button().textContent).toBe("GPT-6.3-Astra · XHigh"));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("agent_model_catalog", expect.anything()));
    await waitFor(() => expect((button() as HTMLButtonElement).disabled).toBe(false));
    expect(button().getAttribute("data-tip")).toContain("GPT-6.3-Astra · XHigh");
    fireEvent.click(button());
    expect((await screen.findByRole("radio", { name: "XHigh" })).getAttribute("aria-checked")).toBe("true");
  });

  it("还没有回合时按存档的模型显示并提供思考档菜单", async () => {
    mount({}, { model: astra.id, effort: "high" });
    await waitFor(() => expect(button().textContent).toBe("GPT-6.3-Astra · High"));
    fireEvent.click(button());
    expect((await screen.findByRole("radio", { name: "High" })).getAttribute("aria-checked")).toBe("true");
  });

  it("目录不可用时仍显示已知的历史档位", async () => {
    mount({ model: astra.id, effort: "xhigh" }, {}, []);
    await waitFor(() => expect(button().textContent).toBe("GPT-6.3-Astra · XHigh"));
  });

  it("缺少实际档位时不拿模型默认值冒充", async () => {
    mount({ model: astra.id });
    await waitFor(() => expect(button().textContent).toBe("GPT-6.3-Astra"));
  });
});
