import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";

vi.mock("../../platform", () => ({ isWindows: () => true }));
import type { BrowserPaneInfo } from "../../api";
import { AgentBarView } from "./AgentBar";

afterEach(cleanup);

const pane = (over: Partial<BrowserPaneInfo> = {}): BrowserPaneInfo => ({ id: 5, owner: 1, url: "http://localhost:5173/", title: "", loading: false, agentActive: true, agentPaused: false, zoom: 1, downloads: [], permission: null, blocked: null, ...over });

describe("浮在网页上的 Agent 提示胶囊", () => {
  it("控制中：写是哪个 agent、在做哪一步，次要按钮「我来接管」", () => {
    const onToggle = vi.fn();
    render(<AgentBarView info={pane({ agentName: "Kimi", agentAction: { kind: "click", target: "登录" } })} pausedFor="0:00" onToggle={onToggle} />);
    const status = screen.getByRole("status").textContent ?? "";
    expect(status).toContain("Kimi 正在操作此页面");
    expect(status).toContain("点击「登录」");
    const takeOver = screen.getByRole("button", { name: "我来接管" });
    expect(takeOver.classList.contains("is-resume")).toBe(false);
    fireEvent.click(takeOver);
    expect(onToggle).toHaveBeenCalledTimes(1);
  });

  it("第二行没字时也占着位置，胶囊高度不随操作跳", () => {
    render(<AgentBarView info={pane({ agentName: "Claude", agentAction: { kind: "click", target: "登录" } })} pausedFor="0:00" onToggle={() => {}} />);
    expect(document.querySelectorAll(".agent-bar-text > span")).toHaveLength(1);
  });

  it("控制中还没有具体一步时，Windows 上说明人工输入暂不生效", () => {
    render(<AgentBarView info={pane()} pausedFor="0:00" onToggle={() => {}} />);
    expect(screen.getByRole("status").textContent).toContain("Agent 正在控制此页面你的点击和输入暂不生效");
  });

  it("接管后：「你在操作」、谁暂停了多久，实心「交还 <名字>」", () => {
    const onToggle = vi.fn();
    const { rerender } = render(<AgentBarView info={pane({ agentActive: false, agentPaused: true })} pausedFor="0:00" onToggle={onToggle} />);
    expect(screen.getByRole("status").textContent).toContain("你在操作Agent 已暂停 · 0:00");
    rerender(<AgentBarView info={pane({ agentActive: false, agentPaused: true, agentName: "Claude" })} pausedFor="1:05" onToggle={onToggle} />);
    expect(screen.getByRole("status").textContent).toContain("Claude 已暂停 · 1:05");
    const resume = screen.getByRole("button", { name: "交还 Claude" });
    expect(resume.classList.contains("is-resume")).toBe(true);
    fireEvent.click(resume);
    expect(onToggle).toHaveBeenCalledTimes(1);
  });
});
