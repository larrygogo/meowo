import { describe, it, expect, vi, afterEach } from "vitest";

// 路径先问在不在（pathLinks.ts）：默认都在；MISSING 里的答「不在」。
const { invoke, MISSING } = vi.hoisted(() => {
  const MISSING = new Set<string>();
  const answer = (cmd: string, args?: unknown) => cmd === "terminal_paths_exist"
    ? Promise.resolve((args as { paths: string[] }).paths.map((path) => !MISSING.has(path)) as unknown)
    : Promise.resolve(null as unknown);
  return { invoke: vi.fn(answer), MISSING };
});
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
import { act, cleanup, fireEvent, render, waitFor } from "@testing-library/react";
import { ChatMarkdown, codeLinkKind, stripLineSuffix } from "./ChatMarkdown";
import { recheckPathLinks, resetPathLinks } from "./pathLinks";

afterEach(() => {
  cleanup();
  invoke.mockClear();
  MISSING.clear();
  resetPathLinks();
});

const linkOf = (root: HTMLElement) => waitFor(() => {
  const code = root.querySelector<HTMLElement>("code.chat-md-link-code");
  if (!code) throw new Error("还不是链接");
  return code;
});
const rejectReveal = (reason: string) => invoke.mockImplementationOnce((cmd: string, args?: unknown) =>
  cmd === "reveal_terminal_path" ? Promise.reject(reason) : invoke.getMockImplementation()!(cmd, args));

describe("行内代码里的网址和路径", () => {
  it("网址与绝对路径；斜杠命令、普通代码不算（相对路径另算 relpath，见下方）", () => {
    expect(codeLinkKind("https://github.com/larrygogo/meowo/pull/142")).toBe("url");
    expect(codeLinkKind("C:\\Users\\me\\meowo\\Meowo_0.8.0_x64-installer.exe")).toBe("path");
    expect(codeLinkKind("D:/dev/web-app")).toBe("path");
    expect(codeLinkKind("\\\\nas\\share\\a.txt")).toBe("path");
    expect(codeLinkKind("/Users/me/project/a.ts")).toBe("path");
    expect(codeLinkKind("/model")).toBeNull();
    expect(codeLinkKind("src/main.ts")).toBe("relpath");
    expect(codeLinkKind("npm test")).toBeNull();
    expect(codeLinkKind("javascript:alert(1)")).toBeNull();
  });

  it("点路径在文件夹里选中，点网址在浏览器打开", async () => {
    const path = "C:\\Users\\me\\Meowo_0.8.0_x64-installer.exe";
    const { container } = render(<ChatMarkdown text={`装这个：\`${path}\`，PR 在 \`https://github.com/x/y/pull/1\``} />);
    await waitFor(() => expect(container.querySelectorAll("code.chat-md-link-code")).toHaveLength(2));
    const codes = container.querySelectorAll("code.chat-md-link-code");
    expect(codes).toHaveLength(2);
    fireEvent.click(codes[0]);
    expect(invoke).toHaveBeenCalledWith("reveal_terminal_path", { cwd: "", path });
    fireEvent.click(codes[1]);
    expect(invoke).toHaveBeenCalledWith("open_link", expect.objectContaining({ url: "https://github.com/x/y/pull/1" }));
  });

  it("带行号的路径：定位前剥掉 :行[:列] 与 (行,列)", async () => {
    expect(stripLineSuffix("C:\\repo\\src\\main.ts:42")).toBe("C:\\repo\\src\\main.ts");
    expect(stripLineSuffix("/home/me/app/a.ts:10:5")).toBe("/home/me/app/a.ts");
    expect(stripLineSuffix("C:\\repo\\a.cpp(12,5)")).toBe("C:\\repo\\a.cpp");
    expect(stripLineSuffix("C:\\repo\\a.cpp(12)")).toBe("C:\\repo\\a.cpp");
    expect(stripLineSuffix("C:\\repo\\v1.2")).toBe("C:\\repo\\v1.2");
    const { container } = render(<ChatMarkdown text={"`/home/me/app/a.ts:10:5`"} />);
    fireEvent.click(await linkOf(container));
    expect(invoke).toHaveBeenCalledWith("reveal_terminal_path", { cwd: "", path: "/home/me/app/a.ts" });
  });

  it("定位失败（不是文件没了）就地提示，不静默", async () => {
    const { container } = render(<ChatMarkdown text={"`C:\\locked\\a.exe`"} />);
    const code = await linkOf(container);
    rejectReveal("拒绝访问");
    fireEvent.click(code);
    await waitFor(() => expect(container.querySelector(".chat-md-link-error [role=status]")?.textContent).toBe("拒绝访问"));
  });

  // 2026-12-04 用户实拍：相对的不是会话目录的路径也做成了链接，点了在句子中间插「路径不存在 ×」。
  it("不存在的路径不做成链接，是普通代码，也就点不出「路径不存在」", async () => {
    MISSING.add("work-log/performance/2026-11.md");
    const { ChatCwdContext } = await import("./chat/chatCwd");
    const { container } = render(<ChatCwdContext.Provider value="C:/w/meowo"><ChatMarkdown text={"草稿在 `work-log/performance/2026-11.md`，另见 `docs/a.md`"} /></ChatCwdContext.Provider>);
    const link = await linkOf(container);
    expect(link.textContent).toBe("docs/a.md");
    expect(container.querySelectorAll("code.chat-md-link-code")).toHaveLength(1);
    expect(invoke).toHaveBeenCalledWith("terminal_paths_exist", { cwd: "C:/w/meowo", paths: ["work-log/performance/2026-11.md", "docs/a.md"] });
    expect(container.querySelector(".chat-md-link-error")).toBeNull();
  });

  it("回合结束再问一遍：这一回合刚写出来的文件变成链接", async () => {
    MISSING.add("C:\\out\\report.md");
    const { container } = render(<ChatMarkdown text={"`C:\\out\\report.md`"} />);
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("terminal_paths_exist", expect.anything()));
    await act(async () => { await new Promise((done) => setTimeout(done, 50)); });
    expect(container.querySelector("code.chat-md-link-code")).toBeNull();
    MISSING.clear();
    act(() => recheckPathLinks());
    await linkOf(container);
  });

  it("查过在、点开时已经没了：退回普通代码，不在句子里插提示", async () => {
    const { container } = render(<ChatMarkdown text={"`C:\\gone\\a.exe`"} />);
    const code = await linkOf(container);
    rejectReveal("路径不存在");
    fireEvent.click(code);
    await waitFor(() => expect(container.querySelector("code.chat-md-link-code")).toBeNull());
    expect(container.querySelector(".chat-md-link-error")).toBeNull();
    expect(container.textContent).toContain("C:\\gone\\a.exe");
  });

  // 做空第一轮 #13（2026-11-12）：原先 4 秒自收，带原因的提示没读完就没了。现在停到用户关或下一次成功。
  it("失败提示不自动消失：10 秒后仍在，× 关掉后焦点回链接", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const { container, getByRole } = render(<ChatMarkdown text={"`C:\\locked\\a.exe`"} />);
      const code = await linkOf(container);
      rejectReveal("拒绝访问");
      fireEvent.click(code);
      await waitFor(() => expect(container.querySelector(".chat-md-link-error")).not.toBeNull());
      await act(async () => { await vi.advanceTimersByTimeAsync(10_000); });
      expect(container.querySelector(".chat-md-link-error [role=status]")?.textContent).toBe("拒绝访问");
      const close = getByRole("button", { name: "关闭" });
      close.focus();
      fireEvent.click(close);
      expect(container.querySelector(".chat-md-link-error")).toBeNull();
      expect(document.activeElement).toBe(code);
    } finally {
      vi.useRealTimers();
    }
  });

  it("再点一次成功就收起失败提示", async () => {
    const { container } = render(<ChatMarkdown text={"`C:\\locked\\a.exe`"} />);
    const code = await linkOf(container);
    rejectReveal("拒绝访问");
    fireEvent.click(code);
    await waitFor(() => expect(container.querySelector(".chat-md-link-error")).not.toBeNull());
    fireEvent.click(code);
    await waitFor(() => expect(container.querySelector(".chat-md-link-error")).toBeNull());
  });

  it("拖选文字松手不算点击", async () => {
    const { container } = render(<ChatMarkdown text={"`C:\\Users\\me\\a.exe`"} />);
    const code = await linkOf(container);
    invoke.mockClear();
    const spy = vi.spyOn(window, "getSelection").mockReturnValue({ toString: () => "Users" } as unknown as Selection);
    fireEvent.click(code);
    spy.mockRestore();
    expect(invoke).not.toHaveBeenCalled();
  });

  it("代码块里的路径不变成链接", () => {
    const { container } = render(<ChatMarkdown text={"```\nC:\\Users\\me\\a.exe\n```"} />);
    expect(container.querySelector("code.chat-md-link-code")).toBeNull();
  });
});

// 2026-11-18 用户截图：中文里网址后面紧跟全角括号和汉字，整句被吞进了链接。
describe("自动链接在中文处收尾", () => {
  it("网址后紧跟「）」和汉字：链接只到网址为止，后面的字照常显示", () => {
    const { container } = render(<ChatMarkdown text="刚才那份文档（https://example.feishu.cn/docx/AbCdEfGhIjKlMnOpQrStUvWx）内容已经都并进来了，要我删掉吗？" />);
    const links = container.querySelectorAll("a");
    expect(links).toHaveLength(1);
    expect(links[0].textContent).toBe("https://example.feishu.cn/docx/AbCdEfGhIjKlMnOpQrStUvWx");
    expect(links[0].getAttribute("href")).toBe("https://example.feishu.cn/docx/AbCdEfGhIjKlMnOpQrStUvWx");
    expect(container.textContent).toContain("）内容已经都并进来了，要我删掉吗？");
  });

  it("网址后直接跟汉字、中文逗号也收尾；作者自己写的 [文字](地址) 不动", () => {
    const { container } = render(<ChatMarkdown text={"见 https://example.com/a/b，然后 www.example.org看看。另见 [说明](https://example.com/说明)"} />);
    const links = [...container.querySelectorAll("a")];
    expect(links.map((a) => a.textContent)).toEqual(["https://example.com/a/b", "www.example.org", "说明"]);
    expect(decodeURI(links[2].getAttribute("href") ?? "")).toBe("https://example.com/说明");
  });
});

// 2026-11-18 用户：`app/src-tauri/target/release/meowo-app.exe` 这种相对路径识别不出来。
describe("行内代码里的相对路径", () => {
  it("带扩展名的多段路径与 ./ ../ ~/ 开头的算路径；分支名、owner/repo、单个文件名不算", async () => {
    const { codeLinkKind } = await import("./ChatMarkdown");
    for (const path of ["app/src-tauri/target/release/meowo-app.exe", "app/src-tauri/target/release/bundle/nsis/Meowo_0.8.3_x64-setup.exe", ".lead/2026/progress.md", "src/main.ts:42", "./run.sh", "../x/y", "~/notes"]) {
      expect(codeLinkKind(path), path).toBe("relpath");
    }
    for (const text of ["fix/scm-switch-flash", "larrygogo/meowo", "README.md", "a/b", "1/2", "STATIC_VCRUNTIME"]) {
      expect(codeLinkKind(text), text).toBeNull();
    }
  });

  it("有会话工作目录时可点，按工作目录定位；没有工作目录时是普通代码", async () => {
    const { ChatCwdContext } = await import("./chat/chatCwd");
    const text = "主程序：`app/src-tauri/target/release/meowo-app.exe`";
    const { container, unmount } = render(<ChatCwdContext.Provider value="C:/w/meowo"><ChatMarkdown text={text} /></ChatCwdContext.Provider>);
    const code = await linkOf(container);
    expect(code?.textContent).toBe("app/src-tauri/target/release/meowo-app.exe");
    fireEvent.click(code);
    expect(invoke).toHaveBeenCalledWith("reveal_terminal_path", { cwd: "C:/w/meowo", path: "app/src-tauri/target/release/meowo-app.exe" });
    unmount();
    const bare = render(<ChatMarkdown text={text} />);
    expect(bare.container.querySelector("code[role=link]")).toBeNull();
  });
});
