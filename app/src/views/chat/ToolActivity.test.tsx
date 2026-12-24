import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { TurnLiveContext } from "./toolState";
import { loadHighlighter } from "./highlight";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { ToolActivity, ActivityGroup, diffText, lineDelta, todoSummary, toolSummary } from "./ToolActivity";
import type { ToolResultItem, ToolUseItem } from "./shared";

afterEach(cleanup);

const write = (content: string, lines: number, truncated = false): ToolUseItem => ({
  type: "tool_use", id: "t1", timestamp: null, name: "Write", kind: "write", summary: "src/a.ts",
  detail: { kind: "write", path: "src/a.ts", content, lines, truncated },
});
const done: ToolResultItem = { type: "tool_result", id: "r1", timestamp: null, tool_use_id: "t1", text: "File created", is_error: false };

/** 写入/编辑在摘要行显示增删规模，展开卡片带文件头与带行号的正文预览。 */
describe("ToolActivity 详情", () => {
  // hljs 懒加载（highlight.ts）：这组验高亮结果，先把引擎加载好。
  beforeAll(() => loadHighlighter());
  it("Write：标题行写增行数，展开是带行号预览，长正文折成「还有 N 行」", () => {
    const body = Array.from({ length: 30 }, (_, i) => `const v${i} = ${i};`).join("\n");
    render(<ToolActivity item={write(body, 30)} result={done} />);
    expect(document.querySelector(".chat-tool-delta")?.textContent).toBe("+30");
    // 有回执的行挂载时不自动展开；内容仍在 DOM 里（details 只是收起）。
    expect(document.querySelector("details.chat-tool")?.hasAttribute("open")).toBe(false);
    expect(document.querySelectorAll(".chat-tool-line").length).toBe(12);
    expect(screen.getByText("v0", { exact: false })).toBeTruthy();
    const more = screen.getByRole("button", { name: "还有 18 行 · 展开全部" });
    fireEvent.click(more);
    expect(document.querySelectorAll(".chat-tool-line").length).toBe(30);
    expect(screen.getByRole("button", { name: "收起预览" })).toBeTruthy();
  });

  it("Write：后端截断的正文展开到底时提示只保留了开头", () => {
    const body = Array.from({ length: 20 }, (_, i) => `line ${i}`).join("\n");
    render(<ToolActivity item={write(body, 2000, true)} result={done} />);
    expect(document.querySelector(".chat-tool-delta")?.textContent).toBe("+2000");
    expect(screen.queryByText("内容过长，只保留了开头")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /展开全部/ }));
    expect(screen.getByText("内容过长，只保留了开头")).toBeTruthy();
  });

  it("Edit：原有行保留为上下文，只把新增的两行标绿且不重复结果文案", () => {
    const item: ToolUseItem = {
      type: "tool_use", id: "t2", timestamp: null, name: "Edit", kind: "edit", summary: "x.rs",
      detail: { kind: "edit", path: "x.rs", old: "let a = 1;", new: "let a = 1;\nlet b = 2;\nlet c = 3;", replace_all: true, truncated: false },
    };
    render(<ToolActivity item={item} result={{ ...done, tool_use_id: "t2" }} />);
    expect(document.querySelector("summary .chat-tool-delta")?.textContent).toBe("+2");
    expect(document.querySelector(".chat-tool-result")).toBeNull();
    expect(document.querySelectorAll(".chat-tool-udiff .chat-tool-line.is-del").length).toBe(0);
    expect(document.querySelectorAll(".chat-tool-udiff .chat-tool-line.is-add").length).toBe(2);
    expect(screen.getByText("全部替换")).toBeTruthy();
  });

  it("Read：Rust 文件内容按语法高亮", () => {
    const item: ToolUseItem = {
      type: "tool_use", id: "read-rs", timestamp: null, name: "Read", kind: "read", summary: "src/auth.rs",
      detail: { kind: "read", path: "src/auth.rs", offset: null, limit: null },
    };
    render(<ToolActivity item={item} result={{ ...done, tool_use_id: "read-rs", text: "let answer = 42;" }} />);
    expect(document.querySelector(".chat-tool-output .hljs-keyword")?.textContent).toBe("let");
    expect(document.querySelector(".chat-tool-state")).toBeNull();
  });

  it("Read：TypeScript 文件内容按语法高亮", () => {
    const item: ToolUseItem = {
      type: "tool_use", id: "read-ts", timestamp: null, name: "Read", kind: "read", summary: "src/a.ts",
      detail: { kind: "read", path: "src/a.ts", offset: null, limit: null },
    };
    render(<ToolActivity item={item} result={{ ...done, tool_use_id: "read-ts", text: "const answer: number = 42;" }} />);
    expect(document.querySelector(".chat-tool-output .hljs-keyword")?.textContent).toBe("const");
    expect(document.querySelector(".chat-tool-output .hljs-built_in")?.textContent).toBe("number");
  });

  it("其他工具：JSON 回执按键名与数字高亮", () => {
    const item: ToolUseItem = { type: "tool_use", id: "json", timestamp: null, name: "CustomTool", kind: "other", summary: "{}" };
    render(<ToolActivity item={item} result={{ ...done, tool_use_id: "json", text: '{"ok":true,"count":2}' }} />);
    expect(document.querySelector(".chat-tool-output .hljs-attr")?.textContent).toBe('"ok"');
    expect(document.querySelector(".chat-tool-output .hljs-number")?.textContent).toBe("2");
  });

  it("Bash：默认一行收起，展开后命令带 $ 记号，描述进悬停提示", () => {
    const item: ToolUseItem = {
      type: "tool_use", id: "t3", timestamp: null, name: "Bash", kind: "run", summary: "cargo test",
      detail: { kind: "command", command: "cargo test", description: "跑测试" },
    };
    render(<TurnLiveContext.Provider value="running"><ToolActivity item={item} /></TurnLiveContext.Provider>);
    expect(document.querySelector(".chat-tool-state")).toBeTruthy();
    expect(document.querySelector("details.chat-tool")?.hasAttribute("open")).toBe(false);
    fireEvent.click(document.querySelector(".chat-tool > summary")!);
    expect(document.querySelector("details.chat-tool")?.hasAttribute("open")).toBe(true);
    expect(document.querySelector(".chat-tool-summary")?.getAttribute("data-tip")).toBe("跑测试");
    expect(document.querySelector(".chat-tool-ln")?.textContent).toBe("$");
    expect(screen.getByText("正在执行，结果尚未返回…")).toBeTruthy();
  });

  it("没有详情的工具行保持原样：只有摘要与回执", () => {
    const item: ToolUseItem = { type: "tool_use", id: "t4", timestamp: null, name: "TaskCreate", kind: "other", summary: "x" };
    render(<ToolActivity item={item} result={{ ...done, tool_use_id: "t4" }} />);
    expect(document.querySelector(".chat-tool-meta")).toBeNull();
    expect(document.querySelector(".chat-tool-code")).toBeNull();
    expect(document.querySelector("details.chat-tool")?.hasAttribute("open")).toBe(false);
  });

  it("活动组：挂载时按 defaultOpen 决定开合，此后同 id 沿用记忆", () => {
    const { unmount } = render(<ActivityGroup id="g1" className="chat-activity-group" defaultOpen><summary>a</summary></ActivityGroup>);
    expect(document.querySelector("details")?.hasAttribute("open")).toBe(true);
    unmount();
    render(<ActivityGroup id="g2" className="chat-activity-group" defaultOpen={false}><summary>b</summary></ActivityGroup>);
    expect(document.querySelector("details")?.hasAttribute("open")).toBe(false);
  });

  it("活动组：同 id 的重挂载沿用记忆，不被新的 defaultOpen 覆盖", () => {
    render(<ActivityGroup id="g3" className="chat-activity-group" defaultOpen><summary>a</summary></ActivityGroup>);
    expect(document.querySelector("details")?.hasAttribute("open")).toBe(true);
    // 流式追加会重建块：同 id 再挂一次，读到的仍是记忆里那份（此处 true），而不是本次
    // 传进来的 defaultOpen=false。
    render(<ActivityGroup id="g3" className="chat-activity-group" defaultOpen={false}><summary>a</summary></ActivityGroup>);
    const all = document.querySelectorAll("details.chat-activity-group");
    expect(all[all.length - 1]?.hasAttribute("open")).toBe(true);
  });

  it("lineDelta：Edit 按真实增删行数、Write 只算新增，其余工具不计", () => {
    expect(lineDelta({ kind: "edit", path: "a.rs", old: "x\ny\nz\n", new: "x\n", replace_all: false, truncated: false })).toEqual({ added: 0, removed: 2 });
    expect(lineDelta({ kind: "write", path: "a.rs", content: "", lines: 225, truncated: false })).toEqual({ added: 225, removed: 0 });
    expect(lineDelta({ kind: "command", command: "ls", description: null })).toBeNull();
    expect(lineDelta(null)).toBeNull();
  });

  it("diffText：三行中只改一行时是 -1 +1，另外两行保留为上下文", () => {
    const diff = diffText(
      "timestamp,\nname,\n// comment",
      "timestamp,\nname: name.clone(),\n// comment",
    );
    expect(diff).toEqual({
      added: 1,
      removed: 1,
      hunks: [{
        old_start: 0,
        new_start: 0,
        lines: [" timestamp,", "-name,", "+name: name.clone(),", " // comment"],
      }],
    });
  });

  it("diffText：相隔较远的两处修改分成两个区块", () => {
    const diff = diffText("a\nb\nc\nd\ne\nf\ng\nh\ni", "a\nB\nc\nd\ne\nf\ng\nh\nI");
    expect(diff.added).toBe(2);
    expect(diff.removed).toBe(2);
    expect(diff.hunks).toHaveLength(2);
  });
});

/// 待办与子任务这两类工具行（2026-11-14 截图自验：待办行是一行 JSON，两类都顶着终端图标）。
describe("待办与子任务的工具行", () => {
  const todo = (name: string, summary: string): ToolUseItem => ({ type: "tool_use", id: `todo-${name}`, timestamp: null, name, kind: "todo", summary, detail: null });
  const row = () => document.querySelector("details.chat-tool > summary")!;

  it.each([
    // 入参形状取自各家工具：条目的文字字段与完成的状态词各不相同。
    ["TodoWrite", '{"todos":[{"content":"读现状","status":"completed","activeForm":"读现状"},{"content":"写方案","status":"in_progress","activeForm":"写方案"},{"content":"补测试","status":"pending","activeForm":"补测试"}]}', "写方案", "1/3"],
    ["TodoList", '{"todos":[{"title":"读现状","status":"done"},{"title":"写方案","status":"pending"}]}', "写方案", "1/2"],
    ["write_todos", '{"todos":[{"description":"读现状","status":"completed"},{"description":"写方案","status":"completed"}]}', "写方案", "2/2"],
    ["todowrite", '{"todos":[{"content":"读现状","status":"in_progress","priority":"high"}]}', "读现状", "0/1"],
  ])("%s：行上是当前那一项和完成进度，不是整包 JSON", (name, summary, text, progress) => {
    render(<ToolActivity item={todo(name, summary)} result={{ ...done, tool_use_id: `todo-${name}` }} />);
    expect(row().querySelector(".chat-tool-verb")?.textContent).toBe("待办");
    expect(row().querySelector(".chat-tool-summary")?.textContent).toBe(text);
    expect(row().querySelector(".chat-tool-count")?.textContent).toBe(progress);
    expect(row().textContent).not.toContain("{");
  });

  it("摘要本来就是一句话（codex update_plan）照原文；被截断的 JSON 不上屏", () => {
    expect(todoSummary("先落盘关卡 B 的决定，再补探针")).toBeNull();
    const view = render(<ToolActivity item={todo("update_plan", "先落盘关卡 B 的决定，再补探针")} result={{ ...done, tool_use_id: "todo-update_plan" }} />);
    expect(row().querySelector(".chat-tool-summary")?.textContent).toBe("先落盘关卡 B 的决定，再补探针");
    expect(row().querySelector(".chat-tool-count")).toBeNull();
    view.unmount();
    render(<ToolActivity item={todo("TodoWrite", '{"todos":[{"content":"很长的一项…')} result={{ ...done, tool_use_id: "todo-TodoWrite" }} />);
    expect(row().querySelector(".chat-tool-summary")?.textContent).toBe("");
  });

  it("待办、子任务各有自己的图标，不与命令行共用终端图标", () => {
    const paths = (item: ToolUseItem) => {
      const view = render(<ToolActivity item={item} />);
      const html = view.container.querySelector(".chat-tool-icon svg")!.innerHTML;
      view.unmount();
      return html;
    };
    const run = paths({ type: "tool_use", id: "i1", timestamp: null, name: "Bash", kind: "run", summary: "ls", detail: null });
    const todoIcon = paths(todo("TodoWrite", "x"));
    const agentIcon = paths({ type: "tool_use", id: "i2", timestamp: null, name: "spawn_agent", kind: "agent", summary: "lead_e2e", detail: null });
    expect(new Set([run, todoIcon, agentIcon]).size).toBe(3);
  });
});

/** 2026-11-18 手机实拍的 Kimi 会话：未归类工具的行上是整包 JSON。挑一个说明性的参数显示，认不出也不摊 JSON。 */
describe("未归类工具的摘要", () => {
  const other = (name: string, summary: string): ToolUseItem => ({ type: "tool_use", id: name, timestamp: null, name, kind: "other", summary });
  it.each([
    ["mcp__lead__dispatch", '{"goal":"整理日期","needsWrite":false}', "派出执行者", "整理日期"],
    ["meowo_dispatch", '{"tasks":[{"goal":"核对表格","needsWrite":true},{"goal":"查文档\\n细节"}]}', "派出执行者", "核对表格 · 查文档"],
    ["mcp__lead__reply", '{"action":"complete","body":"已核对总数"}', "核对成果", "已核对总数"],
    ["meowo_reply", '{"action":"revise","body":"补齐日期"}', "退回修改", "补齐日期"],
  ])("同会话的子任务工具只在展开后显示原参数（%s）", (name, args, label, value) => {
    const item = other(name, args);
    render(<ToolActivity item={item} result={{ ...done, tool_use_id: name }} />);
    const summary = document.querySelector("details.chat-tool summary");
    expect(summary?.textContent).toContain(label);
    expect(summary?.textContent).toContain(value);
    expect(summary?.textContent).not.toMatch(/true|false|complete|reply|dispatch/);
    expect(toolSummary(item, null)).toBe(value);
    expect(document.querySelector("details.chat-tool")?.textContent).toContain(args);
    expect(toolSummary(other("mcp__other__reply", args), null)).not.toBe("核对成果");
  });
  it("后台任务、技能、浏览器各取最有用的那个参数", () => {
    expect(toolSummary(other("WaitFor", '{"task_id":"bash-h6nni6nr","timeout":90}'), null)).toBe("bash-h6nni6nr");
    expect(toolSummary(other("Skill", '{"args":"设计方案","skill":"lead"}'), null)).toBe("lead");
    expect(toolSummary(other("mcp__meowo__browser_navigate", '{"url":"https://ippure.com/"}'), null)).toBe("https://ippure.com/");
    expect(toolSummary(other("mcp__meowo__browser_evaluate", '{"expression":"document.title"}'), null)).toBe("document.title");
  });
  it("认不出的参数把短值连起来，空参数留空，不再显示 JSON", () => {
    expect(toolSummary(other("Foo", '{"a":1,"b":"x","c":{"d":2}}'), null)).toBe("1 · x");
    expect(toolSummary(other("TaskList", "{}"), null)).toBe("");
  });
});

/** 命令行收起时行尾写非 0 退出码与耗时（不用展开看回执）。 */
describe("命令行行尾的退出码与耗时", () => {
  const bash = (): ToolUseItem => ({
    type: "tool_use", id: "b1", timestamp: "2026-12-05T01:00:00.000Z", name: "Bash", kind: "run", summary: "cargo test",
    detail: { kind: "command", command: "cargo test", description: null },
  });
  const ran = (over: Partial<ToolResultItem>): ToolResultItem => ({
    type: "tool_result", id: "r1", timestamp: "2026-12-05T01:00:00.320Z", tool_use_id: "b1", text: "", is_error: false, ...over,
  });
  const tail = () => document.querySelector(".chat-tool > summary .chat-tool-time");

  it("失败：红字退出码 + 毫秒耗时，收着也看得到", () => {
    render(<ToolActivity item={bash()} result={ran({ is_error: true, exit_code: 1, text: "Exit code 1\nerror" })} />);
    expect(document.querySelector("details.chat-tool")?.hasAttribute("open")).toBe(false);
    expect(tail()?.textContent).toBe("退出码 1 · 320ms");
    expect(tail()?.querySelector(".chat-tool-exit")?.textContent).toBe("退出码 1");
  });

  it("成功：退出码 0 不写，只写耗时；超过 1 秒按秒写", () => {
    render(<ToolActivity item={bash()} result={ran({ exit_code: 0 })} />);
    expect(tail()?.textContent).toBe("320ms");
    expect(tail()?.querySelector(".chat-tool-exit")).toBeNull();
    cleanup();
    render(<ToolActivity item={bash()} result={ran({ timestamp: "2026-12-05T01:00:03.400Z" })} />);
    expect(tail()?.textContent).toBe("3s");
  });

  it("被打断的不写退出码；别的工具不到 1 秒仍不报耗时", () => {
    render(<ToolActivity item={bash()} result={ran({ interrupted: true, exit_code: 130, is_error: true })} />);
    expect(document.querySelector(".chat-tool-exit")).toBeNull();
    cleanup();
    render(<ToolActivity item={{ ...write("a", 1), timestamp: "2026-12-05T01:00:00.000Z" }} result={{ ...done, timestamp: "2026-12-05T01:00:00.320Z" }} />);
    expect(document.querySelector(".chat-tool-time")).toBeNull();
  });
});
