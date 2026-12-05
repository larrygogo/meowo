import { afterEach, describe, expect, it, vi } from "vitest";

// 路径先问在不在（pathLinks.ts）：默认都在；MISSING 里的答「不在」。
const { invoke, MISSING } = vi.hoisted(() => {
  const MISSING = new Set<string>();
  const answer = (cmd: string, args?: unknown) => cmd === "terminal_paths_exist"
    ? Promise.resolve((args as { paths: string[] }).paths.map((path) => !MISSING.has(path)) as unknown)
    : Promise.resolve(null as unknown);
  return { invoke: vi.fn(answer), MISSING };
});
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

import type { ReactNode } from "react";
import { cleanup, fireEvent, render, waitFor } from "@testing-library/react";
import { ChatMarkdown } from "../ChatMarkdown";
import { resetPathLinks } from "../pathLinks";
import { ChatCwdContext } from "./chatCwd";
import { localFileTarget, RevealFileContext, type RevealFile } from "./panelReveal";
import { revealIn, EMPTY_PANEL } from "./panelTabs";
import { ReadTool } from "./tools/ReadTool";
import { GenericTool } from "./tools/GenericTool";
import type { ToolUseItem } from "./shared";

afterEach(() => {
  cleanup();
  invoke.mockClear();
  MISSING.clear();
  resetPathLinks();
});

function withPanel(node: ReactNode, inPanel = true) {
  const reveal: RevealFile = { open: vi.fn(), inPanel: vi.fn(() => inPanel) };
  const view = render(
    <ChatCwdContext.Provider value="C:/repo">
      <RevealFileContext.Provider value={reveal}>{node}</RevealFileContext.Provider>
    </ChatCwdContext.Provider>,
  );
  return { ...view, reveal };
}

const fileLink = (root: HTMLElement, selector: string) => waitFor(() => {
  const link = root.querySelector<HTMLElement>(selector);
  if (!link) throw new Error("还不是链接");
  return link;
});

describe("markdown 链接的目标是不是本地文件", () => {
  it("相对、绝对、file: 网址，带不带行号", () => {
    expect(localFileTarget("src/x.ts:42")).toEqual({ path: "src/x.ts", line: 42 });
    expect(localFileTarget("x.ts:10:5")).toEqual({ path: "x.ts", line: 10 });
    expect(localFileTarget("C:\\repo\\a.cpp(12,5)")).toEqual({ path: "C:\\repo\\a.cpp", line: 12 });
    expect(localFileTarget("/home/me/a.ts#L7-L9")).toEqual({ path: "/home/me/a.ts", line: 7 });
    expect(localFileTarget("docs/README.md#安装")).toEqual({ path: "docs/README.md", line: null });
    expect(localFileTarget("file:///C:/repo/my%20file.ts")).toEqual({ path: "C:/repo/my file.ts", line: null });
    expect(localFileTarget("D:/dev/app.ts")).toEqual({ path: "D:/dev/app.ts", line: null });
  });

  it("网址、别的 scheme、只有锚点、目录都不算", () => {
    expect(localFileTarget("mailto:a@b.c")).toBeNull();
    expect(localFileTarget("vscode://file/a.ts")).toBeNull();
    expect(localFileTarget("#安装")).toBeNull();
    expect(localFileTarget("//cdn.example.com/a.js")).toBeNull();
    expect(localFileTarget("src/views/")).toBeNull();
    expect(localFileTarget("")).toBeNull();
  });
});

describe("回复里指向本地文件的链接", () => {
  it("文件在：点了在面板打开并带上行号", async () => {
    const { container, reveal } = withPanel(<ChatMarkdown text="改在 [x.ts](src/x.ts:42) 里" />);
    const link = await fileLink(container, ".chat-md-file-link");
    expect(link.textContent).toBe("x.ts");
    expect(link.getAttribute("data-tip")).toBe("在「文件」中打开");
    fireEvent.click(link);
    expect(reveal.open).toHaveBeenCalledWith("src/x.ts", 42);
    expect(invoke).toHaveBeenCalledWith("terminal_paths_exist", { cwd: "C:/repo", paths: ["src/x.ts"] });
  });

  it("文件不在：保持纯文字", async () => {
    MISSING.add("src/gone.ts");
    const { container } = withPanel(<ChatMarkdown text="见 [gone](src/gone.ts)" />);
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("terminal_paths_exist", expect.anything()));
    await new Promise((r) => setTimeout(r, 0));
    expect(container.querySelector(".chat-md-file-link")).toBeNull();
    expect(container.textContent).toContain("见 gone");
  });

  it("没有右侧面板（手机远程页不提供）：纯文字，也不去问", async () => {
    const { container } = render(<ChatCwdContext.Provider value="C:/repo"><ChatMarkdown text="[x.ts](src/x.ts)" /></ChatCwdContext.Provider>);
    await new Promise((r) => setTimeout(r, 50));
    expect(container.querySelector(".chat-md-file-link")).toBeNull();
    expect(invoke).not.toHaveBeenCalledWith("terminal_paths_exist", expect.anything());
  });

  it("面板浏览不到的位置：提示写在文件夹中显示", async () => {
    const { container } = withPanel(<ChatMarkdown text="[notes](D:/elsewhere/notes.md)" />, false);
    const link = await fileLink(container, ".chat-md-file-link");
    expect(link.getAttribute("data-tip")).toBe("点击在文件夹中显示");
  });
});

describe("读取、搜索行上的路径", () => {
  const use = (name: string, detail: ToolUseItem["detail"]): ToolUseItem =>
    ({ type: "tool_use", id: "t1", timestamp: null, name, kind: name === "Read" ? "read" : "search", summary: "", detail } as unknown as ToolUseItem);

  it("读取：点路径在面板打开、从读的那一行起，不顺带展开这一行", async () => {
    const { container, reveal } = withPanel(<ReadTool item={use("Read", { kind: "read", path: "C:/repo/src/a.ts", offset: 120, limit: 40 })} />);
    const link = await fileLink(container, ".chat-file-link");
    const details = container.querySelector("details");
    fireEvent.click(link);
    expect(reveal.open).toHaveBeenCalledWith("C:/repo/src/a.ts", 120);
    expect(details!.open).toBe(false);
    // 对照：点行上别处照常展开。
    fireEvent.click(container.querySelector("summary")!);
    expect(details!.open).toBe(true);
  });

  it("在单个文件里搜：路径可点；搜目录不可点", async () => {
    const { container, reveal } = withPanel(<GenericTool item={use("Grep", { kind: "search", pattern: "useT", path: "C:/repo/src/a.ts", glob: null })} />);
    const link = await fileLink(container, ".chat-file-link");
    expect(link.textContent).toBe("src/a.ts");
    fireEvent.click(link);
    expect(reveal.open).toHaveBeenCalledWith("C:/repo/src/a.ts", null);
    cleanup();
    const dir = withPanel(<GenericTool item={use("Grep", { kind: "search", pattern: "useT", path: "C:/repo/src", glob: null })} />);
    await new Promise((r) => setTimeout(r, 50));
    expect(dir.container.querySelector(".chat-file-link")).toBeNull();
    expect(dir.container.textContent).toContain("useT src");
  });
});

describe("面板的打开请求带上行号", () => {
  it("revealIn 记下行号，没给就是 null", () => {
    expect(revealIn(EMPTY_PANEL, "files", "C:/repo/a.ts", 42).reveal).toMatchObject({ tab: "files", path: "C:/repo/a.ts", line: 42 });
    expect(revealIn(EMPTY_PANEL, "files", "C:/repo/a.ts").reveal?.line).toBeNull();
  });
});
