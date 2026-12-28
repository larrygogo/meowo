import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import type { GitDiffSummaryDto, RepoChangesDto } from "../../api";
import type { ReviewComment } from "./diffComments";
import { ChangesView, FilesView, PathMentionContext } from "./GitDiffView";
import { LegacyRemotePanel as GitDiffView } from "../../features/sidePanel/testing";
import type { RemotePanelTab } from "../../features/sidePanel/RemotePanel";
import { markRemoteUi } from "../../remoteMode";
import type { WorkspaceFileClient } from "../../features/workspace/fileClient";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
  convertFileSrc: (path: string) => `asset://localhost/${encodeURIComponent(path)}`,
}));

const DIFF = ["diff --git a/src/a.ts b/src/a.ts", "--- a/src/a.ts", "+++ b/src/a.ts", "@@ -10,2 +10,2 @@", " keep", "-old", "+new"].join("\n");
const summary: GitDiffSummaryDto = { gitAvailable: true, isRepo: true, branch: "main", ahead: null, behind: null, files: [{ path: "src/a.ts", status: "M", additions: 1, deletions: 1 }] };

afterEach(cleanup);

function renderPanel(comments: ReviewComment[] = [], touchedPaths: string[] = []) {
  vi.mocked(invoke).mockImplementation(async (command: string) => {
    if (command === "git_file_diff") return { path: "src/a.ts", status: "M", diff: DIFF, truncated: false };
    return [];
  });
  const onAddComment = vi.fn();
  const onRemoveComment = vi.fn();
  const onCollapse = vi.fn();
  render(
    <GitDiffView
      cwd={"C:\\repo"}
      summary={summary}
      width={420}
      collapsed={false}
      maximized={false}
      onCollapse={onCollapse}
      onToggleMaximize={() => {}}
      comments={comments}
      onAddComment={onAddComment}
      onRemoveComment={onRemoveComment}
      touchedPaths={touchedPaths}
    />,
  );
  return { onAddComment, onRemoveComment, onCollapse };
}

describe("GitDiffView 行数与本会话过滤", () => {
  it("文件后面显示增删行数;改动范围切本会话 / 本轮只留对应碰过的文件", () => {
    const many: GitDiffSummaryDto = {
      ...summary,
      files: [
        { path: "src/a.ts", status: "M", additions: 12, deletions: 3 },
        { path: "src/b.ts", status: "M", additions: 1, deletions: 0 },
        { path: "logo.png", status: "M", additions: null, deletions: null },
      ],
    };
    vi.mocked(invoke).mockResolvedValue([]);
    render(
      <GitDiffView
        cwd={"C:\\repo"}        summary={many} width={420} collapsed={false} maximized={false} onCollapse={() => {}} onToggleMaximize={() => {}}
        comments={[]} onAddComment={() => {}} onRemoveComment={() => {}}
        touchedPaths={["c:/repo/src/a.ts", "c:/repo/src/b.ts"]}
        turnTouchedPaths={["c:/repo/src/b.ts"]}
      />,
    );
    const rowA = screen.getByRole("button", { name: /a\.ts/ }).closest(".scm-row")!;
    expect(rowA.textContent).toContain("+12");
    expect(rowA.textContent).toContain("−3");
    // 二进制数不出行数,不显示。
    expect(screen.getByRole("button", { name: /logo\.png/ }).closest(".scm-row")!.querySelector(".chat-diff-lines")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "本会话 2" }));
    expect(screen.queryByRole("button", { name: /logo\.png/ })).toBeNull();
    expect(screen.getByRole("button", { name: /a\.ts/ })).toBeTruthy();
    // 本轮（最后一条用户消息之后）只碰了 b.ts。
    fireEvent.click(screen.getByRole("button", { name: "本回合 1" }));
    expect(screen.queryByRole("button", { name: /a\.ts/ })).toBeNull();
    expect(screen.getByRole("button", { name: /b\.ts/ })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "全部" }));
    expect(screen.getByRole("button", { name: /logo\.png/ })).toBeTruthy();
  });
});

describe("GitDiffView 分支行", () => {
  /// 领先/落后远程（对照 Kimi）：agent 提交后没推送，分支行直接显示 ↑N；为 0 或没有上游不显示。
  it("分支名后显示领先/落后远程的提交数", () => {
    vi.mocked(invoke).mockResolvedValue([]);
    const props = {
      cwd: "C:\\repo",      width: 420, collapsed: false, maximized: false, onCollapse: () => {}, onToggleMaximize: () => {},
      comments: [], onAddComment: () => {}, onRemoveComment: () => {}, touchedPaths: [],
    };
    const { rerender } = render(<GitDiffView {...props} summary={{ ...summary, ahead: 2, behind: 0 }} />);
    expect(screen.getByText("↑2").getAttribute("data-tip")).toBe("领先远程 2 个提交，尚未推送");
    expect(screen.queryByText(/↓/)).toBeNull();
    rerender(<GitDiffView {...props} summary={{ ...summary, ahead: null, behind: null }} />);
    expect(screen.queryByText(/↑/)).toBeNull();
  });
});

describe("GitDiffView 行评论", () => {
  it("点行左缘的 + 写评论,Enter 交给上层,带上路径、行号与那行代码", async () => {
    const { onAddComment, onCollapse } = renderPanel();
    fireEvent.click(screen.getByRole("button", { name: /a\.ts/ }));
    const adds = await screen.findAllByRole("button", { name: "评论这一行" });
    // keep / old / new 三行可评论,头行与 @@ 不可。
    expect(adds).toHaveLength(3);
    fireEvent.click(adds[1]);
    const box = screen.getByPlaceholderText("写下对这一行的意见，Enter 添加");
    // Esc 只关评论框,不收起整个面板。
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onCollapse).not.toHaveBeenCalled();
    expect(screen.queryByPlaceholderText("写下对这一行的意见，Enter 添加")).toBeNull();

    fireEvent.click(adds[1]);
    fireEvent.change(screen.getByPlaceholderText("写下对这一行的意见，Enter 添加"), { target: { value: "别删这行" } });
    fireEvent.keyDown(screen.getByPlaceholderText("写下对这一行的意见，Enter 添加"), { key: "Enter" });
    expect(onAddComment).toHaveBeenCalledWith({ path: "src/a.ts", side: "old", line: 11, code: "old", text: "别删这行" }, "C:\\repo");
    expect(box.isConnected).toBe(false);

    fireEvent.keyDown(window, { key: "Escape" });
    expect(onCollapse).toHaveBeenCalledTimes(1);
  });

  it("已有评论显示在对应行下面,文件树上标条数,× 删除", async () => {
    const comment: ReviewComment = { id: "c1", dir: "C:\\repo", path: "src/a.ts", side: "new", line: 11, code: "new", text: "命名再想想" };
    const { onRemoveComment } = renderPanel([comment, { ...comment, id: "c2", dir: "D:\\other" }]);
    // 别的仓的评论不算进来。
    expect(screen.getByLabelText("1 条改动评论").textContent).toBe("1");
    fireEvent.click(screen.getByRole("button", { name: /a\.ts/ }));
    const note = await screen.findByText("命名再想想");
    fireEvent.click(within(note.parentElement!).getByRole("button", { name: "删除评论" }));
    expect(onRemoveComment).toHaveBeenCalledWith("c1");
  });
});

describe("GitDiffView 受控页签", () => {
  it("顶栏可直达文件树，面板内切页通过回调交给上层", async () => {
    vi.mocked(invoke).mockResolvedValue([]);
    const onTabChange = vi.fn();
    render(
      <GitDiffView
        cwd={"C:\\repo"}        summary={summary} width={420} collapsed={false} maximized={false} onCollapse={() => {}} onToggleMaximize={() => {}}
        comments={[]} onAddComment={() => {}} onRemoveComment={() => {}} touchedPaths={[]}
        activeTab="files" onTabChange={onTabChange}
      />,
    );
    expect(await screen.findByPlaceholderText("搜索文件名或内容…")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "更改" }));
    expect(onTabChange).toHaveBeenCalledWith("changes");
  });
});

describe("GitDiffView 远程头行", () => {
  afterEach(() => {
    (globalThis as Record<string, unknown>).__MEOWO_REMOTE__ = undefined;
    document.body.classList.remove("remote-ui");
  });

  // 手机有 Git 改动时默认「更改」，可切到文件；非 Git 则直接显示文件。
  it("手机头行是「返回 + 更改」，返回即收起面板", async () => {
    markRemoteUi();
    const { onCollapse } = renderPanel();
    // 只看头行：下面「源代码管理」里有同名的「更改」分组标题。
    const head = within(document.querySelector(".chat-diff-head") as HTMLElement);
    expect(head.queryByRole("button", { name: "收起面板" })).toBeNull();
    expect(head.getByRole("tab", { name: "更改", selected: true })).toBeTruthy();
    expect(head.getByRole("tab", { name: "文件", selected: false })).toBeTruthy();
    fireEvent.click(head.getByRole("button", { name: "返回" }));
    expect(onCollapse).toHaveBeenCalled();
  });

  it("手机在受控页签下仍能切换更改与文件", async () => {
    markRemoteUi();
    vi.mocked(invoke).mockResolvedValue([]);
    function Controlled() {
      const [tab, setTab] = useState<RemotePanelTab>("changes");
      return <GitDiffView cwd="C:/repo" summary={summary} width={420} collapsed={false} maximized
        onCollapse={() => {}} onToggleMaximize={() => {}} comments={[]} onAddComment={() => {}} onRemoveComment={() => {}}
        touchedPaths={[]} activeTab={tab} onTabChange={setTab} />;
    }
    render(<Controlled />);
    expect(screen.getByRole("tab", { name: "更改", selected: true })).toBeTruthy();
    fireEvent.click(screen.getByRole("tab", { name: "文件" }));
    expect(screen.getByRole("tab", { name: "文件", selected: true })).toBeTruthy();
    expect(await screen.findByPlaceholderText("搜索文件名或内容…")).toBeTruthy();
    fireEvent.click(screen.getByRole("tab", { name: "更改" }));
    expect(screen.getByRole("tab", { name: "更改", selected: true })).toBeTruthy();
  });

  it("手机在非 Git 会话中直接读取并显示当前文件", async () => {
    markRemoteUi();
    vi.mocked(invoke).mockImplementation(async (command: string) => {
      if (command === "list_dir_entries") return [{ name: "note.ts", relPath: "note.ts", isDir: false }];
      if (command === "read_file_text") return { relPath: "note.ts", text: "export const edited = true;\n", truncated: false, binary: false };
      return [];
    });
    const { container } = render(
      <GitDiffView cwd="C:/plain" summary={{ ...summary, isRepo: false, branch: null, files: [] }} width={420} collapsed={false} maximized
        onCollapse={() => {}} onToggleMaximize={() => {}} comments={[]} onAddComment={() => {}} onRemoveComment={() => {}} touchedPaths={[]} />,
    );
    expect(document.querySelector(".chat-diff-title")?.textContent).toBe("文件");
    expect(screen.queryByText("当前目录不在 git 仓库中")).toBeNull();
    fireEvent.click(await screen.findByText("note.ts"));
    await waitFor(() => expect(container.querySelector(".chat-files-preview pre")?.textContent).toContain("edited = true"));
    expect(screen.queryByRole("button", { name: "打开" })).toBeNull();
    expect(invoke).not.toHaveBeenCalledWith("list_file_openers", { cwd: "C:/plain", rel: "note.ts" });
    expect(invoke).toHaveBeenCalledWith("read_file_text", { cwd: "C:/plain", rel: "note.ts", sessionCwd: "C:/plain" });
  });

  // 路径菜单里全是在电脑上开程序、定位文件、复制电脑绝对路径的动作，手机长按不该弹出来。
  it("手机长按文件树行不出路径菜单", async () => {
    markRemoteUi();
    const client: WorkspaceFileClient = {
      list: vi.fn().mockResolvedValue([
        { name: "src", relPath: "src", isDir: true },
        { name: "a.ts", relPath: "a.ts", isDir: false },
      ]),
      readText: vi.fn(),
      readImage: vi.fn(),
      search: vi.fn(),
    };
    render(<FilesView cwd="C:/repo" sessionCwd="C:/repo" client={client} />);
    fireEvent.contextMenu(await screen.findByText("a.ts"), { clientX: 10, clientY: 10 });
    fireEvent.contextMenu(screen.getByText("src"), { clientX: 10, clientY: 10 });
    expect(screen.queryByRole("menu")).toBeNull();
  });

  // 手机「更改」切到 worktree / 子仓库后 cwd 不是会话目录，读图要带上会话目录，桥才认得这个仓库。
  it("手机「更改」里点开改过的图片，读图带上会话目录", async () => {
    markRemoteUi();
    vi.mocked(invoke).mockImplementation(async (command: string) => {
      if (command === "read_image_preview") return { dataUrl: "data:image/png;base64,AA==", tooLarge: false };
      if (command === "git_file_diff") return { path: "logo.png", status: "M", diff: "(binary file)", truncated: false };
      return [];
    });
    render(
      <ChangesView cwd="C:/repo-wt" sessionCwd="C:/repo" summary={{ ...summary, files: [{ path: "logo.png", status: "M", additions: null, deletions: null }] }}
        comments={[]} touchedPaths={[]} turnTouchedPaths={[]} onAddComment={() => {}} onRemoveComment={() => {}} escOverrideRef={{ current: null }} />,
    );
    fireEvent.click(screen.getByRole("button", { name: /logo\.png/ }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("read_image_preview", { cwd: "C:/repo-wt", rel: "logo.png", sessionCwd: "C:/repo" }));
    fireEvent.click(await screen.findByAltText("logo.png"), { detail: 1 });
    expect(screen.getByRole("dialog", { name: "logo.png" })).toBeTruthy();
  });
});

describe("GitDiffView 列表 / 树形（对照 Kimi 改动面板）", () => {
  afterEach(() => localStorage.clear());
  // 2026-11-09 改成 VS Code 源代码管理样式：列表是「文件名 + 灰色目录」，状态是行尾字母（用户要求）。
  it("默认列表一行一个文件（文件名 + 灰色目录），行尾是状态字母；切到树形按目录收拢并记住", () => {
    vi.mocked(invoke).mockResolvedValue([]);
    const props = {
      cwd: "C:\repo", width: 420, collapsed: false, maximized: false, onCollapse: () => {}, onToggleMaximize: () => {},
      comments: [], onAddComment: () => {}, onRemoveComment: () => {}, touchedPaths: [],
    };
    const files = [
      { path: "app/shot.png", status: "U", additions: null, deletions: null },
      { path: "app/src/views/chat/PillSelect.tsx", status: "A", additions: 80, deletions: 0 },
      { path: "README.md", status: "D", additions: 0, deletions: 3 },
    ];
    const { unmount } = render(<GitDiffView {...props} summary={{ ...summary, files }} />);
    expect(screen.getByRole("button", { name: "列表" }).getAttribute("aria-pressed")).toBe("true");
    const row = screen.getByText("PillSelect.tsx").closest(".scm-row")!;
    expect(row.querySelector(".scm-dir")?.textContent).toBe("app/src/views/chat");
    expect(row.querySelector(".scm-status")?.textContent).toBe("A");
    expect(screen.getByText("README.md").closest(".scm-row")!.querySelector(".scm-status")?.textContent).toBe("D");
    expect(screen.getByText("shot.png").closest(".scm-row")!.querySelector(".scm-status")?.textContent).toBe("U");

    fireEvent.click(screen.getByRole("button", { name: "树形" }));
    expect(document.querySelector(".scm-dir")).toBeNull();
    expect(screen.getByText("PillSelect.tsx")).toBeTruthy();
    unmount();
    render(<GitDiffView {...props} summary={{ ...summary, files }} />);
    expect(screen.getByRole("button", { name: "树形" }).getAttribute("aria-pressed")).toBe("true");
  });
});

describe("GitDiffView 文件页：树与预览同时在场（对照 Kimi）", () => {
  it("桌面双击侧栏图片查看大图，Esc 只关闭大图，保留选中和焦点", async () => {
    vi.mocked(invoke).mockImplementation(async (command: string) => {
      if (command === "list_dir_entries") return [{ name: "shot.png", relPath: "shot.png", isDir: false }];
      if (command === "read_image_preview") return { dataUrl: "data:image/png;base64,AA==", tooLarge: false };
      return [];
    });
    const onCollapse = vi.fn();
    render(<GitDiffView cwd="C:/repo" summary={summary} width={420} collapsed={false} maximized={false}
      onCollapse={onCollapse} onToggleMaximize={() => {}} comments={[]} onAddComment={() => {}} onRemoveComment={() => {}}
      touchedPaths={[]} activeTab="files" />);
    fireEvent.click(await screen.findByText("shot.png"));
    const image = await screen.findByAltText("shot.png");
    fireEvent.click(image, { detail: 1 });
    expect(screen.queryByRole("dialog")).toBeNull();
    fireEvent.doubleClick(image);
    const dialog = screen.getByRole("dialog", { name: "shot.png" });
    expect(within(dialog).getByAltText("shot.png").getAttribute("src")).toBe(image.getAttribute("src"));
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onCollapse).not.toHaveBeenCalled();
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByAltText("shot.png")).toBe(image);
    expect(document.activeElement).toBe(screen.getByRole("button", { name: /查看大图/ }));
  });

  it("无法预览的文件显示文件提示，不提示查看二进制差异", async () => {
    vi.mocked(invoke).mockImplementation(async (command: string) => {
      if (command === "read_file_text") return { relPath: "data.bin", text: "", truncated: false, binary: true };
      return [];
    });
    render(<FilesView cwd="C:/repo" reveal={{ rel: "data.bin", nonce: 1 }} />);
    expect(await screen.findByText("无法预览此文件")).toBeTruthy();
  });

  it("点文件后树仍挂着并标出当前文件，宽面板由 CSS 并排、窄面板只显示预览", async () => {
    vi.mocked(invoke).mockImplementation(async (command: string) => {
      if (command === "list_dir_entries") return [
        { name: "a.ts", relPath: "a.ts", isDir: false },
        { name: "b.ts", relPath: "b.ts", isDir: false },
      ];
      if (command === "read_file_text") return { relPath: "a.ts", text: "export const a = 1;\n", truncated: false, binary: false };
      return [];
    });
    const { container } = render(
      <GitDiffView cwd="C:\repo" summary={summary} width={420} collapsed={false} maximized={false}
        onCollapse={() => {}} onToggleMaximize={() => {}} comments={[]} onAddComment={() => {}} onRemoveComment={() => {}}
        touchedPaths={[]} activeTab="files" onTabChange={() => {}} />,
    );
    fireEvent.click(await screen.findByText("a.ts"));
    // 高亮把代码拆成多段，按预览区整段文本断言。
    await waitFor(() => expect(container.querySelector(".chat-files-preview pre")?.textContent).toContain("export const a"));
    const files = container.querySelector(".chat-files")!;
    expect(files.className).toContain("has-selection");
    // 树没卸载：并排时直接点下一个文件，不用先返回。
    const row = within(files.querySelector(".chat-files-browse") as HTMLElement).getByText("a.ts").closest("button")!;
    expect(row.getAttribute("aria-current")).toBe("true");
    expect(within(files.querySelector(".chat-files-browse") as HTMLElement).getByText("b.ts")).toBeTruthy();
  });

  it("文件组件通过 WorkspaceFileClient 读取，并传递会话授权目录", async () => {
    const client: WorkspaceFileClient = {
      list: vi.fn().mockResolvedValue([{ name: "a.ts", relPath: "a.ts", isDir: false }]),
      readText: vi.fn().mockResolvedValue({ relPath: "a.ts", text: "edited", truncated: false, binary: false }),
      readImage: vi.fn(),
      search: vi.fn(),
    };
    render(<FilesView cwd="C:/w/front" sessionCwd="C:/m/workspaces/shop-1" client={client} />);
    await screen.findByText("a.ts");
    fireEvent.click(screen.getByText("a.ts"));
    await screen.findByText("edited");
    expect(client.list).toHaveBeenCalledWith("C:/w/front", "", "C:/m/workspaces/shop-1");
    expect(client.readText).toHaveBeenCalledWith("C:/w/front", "a.ts", "C:/m/workspaces/shop-1");
  });

  it("更改：旧/新两列行号，自动换行开关记住；没有改动时说工作区干净", async () => {
    localStorage.removeItem("meowo-code-wrap");
    const { container } = render(<ChangesHarness />);
    fireEvent.click(screen.getByRole("button", { name: /a\.ts/ }));
    await waitFor(() => expect(container.querySelector(".chat-diff-row")).toBeTruthy());
    const rows = Array.from(container.querySelectorAll(".chat-diff-row"));
    const nos = rows.map((row) => [row.querySelector(".is-old")?.textContent, row.querySelector(".is-new")?.textContent]);
    expect(nos).toEqual([["10", "10"], ["11", ""], ["", "11"]]);
    const wrap = screen.getByRole("button", { name: "自动换行" });
    fireEvent.click(wrap);
    expect(container.querySelector("pre")!.className).toContain("is-wrap");
    expect(localStorage.getItem("meowo-code-wrap")).toBe("1");
    cleanup();
    render(<ChangesHarness summary={{ ...summary, files: [] }} />);
    expect(screen.getByText("工作区干净，无改动")).toBeTruthy();
  });

  it("更改：面板可见时后台发现打开的文件变了，刷新亮成橙色，点了才换", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      let diff = DIFF;
      vi.mocked(invoke).mockImplementation(async (command: string) => (command === "git_file_diff" ? { path: "src/a.ts", status: "M", diff, truncated: false } : []));
      const { container } = render(<ChangesHarness live />);
      fireEvent.click(screen.getByRole("button", { name: /a\.ts/ }));
      await waitFor(() => expect(container.querySelector("pre")?.textContent).toContain("new"));
      expect(screen.getByRole("button", { name: "刷新" }).className).not.toContain("is-stale");
      diff = DIFF.replace("+new", "+newer");
      await vi.advanceTimersByTimeAsync(5100);
      const stale = await screen.findByRole("button", { name: "文件有更新，点击刷新" });
      expect(stale.className).toContain("is-stale");
      // 没点之前眼前的内容不动。
      expect(container.querySelector("pre")?.textContent).not.toContain("newer");
      fireEvent.click(stale);
      await waitFor(() => expect(container.querySelector("pre")?.textContent).toContain("newer"));
      expect(screen.getByRole("button", { name: "刷新" }).className).not.toContain("is-stale");
    } finally {
      vi.useRealTimers();
    }
  });

  it("文件：树行「…」里有添加到对话；压成一行的 JSON 展开显示；文件树位置记住", async () => {
    localStorage.removeItem("meowo-file-tree-position");
    vi.mocked(invoke).mockImplementation(async (command: string) => {
      if (command === "list_dir_entries") return [{ name: "data.json", relPath: "data.json", isDir: false }];
      if (command === "read_file_text") return { relPath: "data.json", text: '{"a":1,"b":[2]}', truncated: false, binary: false };
      return [];
    });
    const mention = vi.fn();
    const { container } = render(
      <PathMentionContext.Provider value={mention}>
        <FilesView cwd="C:
epo" />
      </PathMentionContext.Provider>,
    );
    fireEvent.click(await screen.findByRole("button", { name: "更多操作" }));
    fireEvent.click(screen.getByRole("menuitem", { name: /添加到对话/ }));
    expect(mention).toHaveBeenCalledWith("data.json");

    fireEvent.click(screen.getByText("data.json"));
    await waitFor(() => expect(container.querySelector(".chat-files-preview pre")?.textContent).toContain('"a": 1'));
    expect(container.querySelectorAll(".chat-files-preview pre > div").length).toBeGreaterThan(1);

    fireEvent.click(screen.getByRole("button", { name: "文件树位置" }));
    fireEvent.click(screen.getByRole("menuitem", { name: /放在右侧/ }));
    expect(container.querySelector(".chat-files")!.className).toContain("is-tree-right");
    expect(localStorage.getItem("meowo-file-tree-position")).toBe("right");
  });

  it("更改列表和文件搜索结果的行尾也有「…」；已删除的文件没有", async () => {
    const withDeleted: GitDiffSummaryDto = { ...summary, files: [...summary.files, { path: "gone.ts", status: "D", additions: 0, deletions: 3 }] };
    render(<ChangesHarness summary={withDeleted} />);
    expect(screen.getAllByRole("button", { name: "更多操作" })).toHaveLength(1);
    fireEvent.click(screen.getByRole("button", { name: "更多操作" }));
    expect(screen.getByRole("menuitem", { name: /复制路径/ })).toBeTruthy();
    cleanup();

    vi.mocked(invoke).mockImplementation(async (command: string) => {
      if (command === "search_project_files") return { files: [{ relPath: "src/a.ts", isDir: false, lines: [{ line: 3, preview: "const needle = 1;" }], totalLineMatches: 1 }], truncated: false };
      return [];
    });
    render(<FilesView cwd="C:\\repo" />);
    fireEvent.change(screen.getByPlaceholderText("搜索文件名或内容…"), { target: { value: "needle" } });
    await screen.findByText("src/a.ts");
    fireEvent.click(screen.getByRole("button", { name: "更多操作" }));
    expect(screen.getByRole("menuitem", { name: /在文件管理器中显示|定位/ })).toBeTruthy();
  });

  it("文件：分隔条用键盘调宽，夹在 160–400 之间", async () => {
    localStorage.removeItem("meowo-file-tree-width");
    localStorage.removeItem("meowo-file-tree-position");
    vi.mocked(invoke).mockResolvedValue([]);
    const { container } = render(<FilesView cwd="C:
epo" />);
    const bar = screen.getByRole("separator", { name: "调整文件树宽度" });
    expect(bar.getAttribute("aria-valuenow")).toBe("224");
    fireEvent.keyDown(bar, { key: "ArrowRight", shiftKey: true });
    expect(bar.getAttribute("aria-valuenow")).toBe("272");
    for (let i = 0; i < 10; i += 1) fireEvent.keyDown(bar, { key: "ArrowRight", shiftKey: true });
    expect(bar.getAttribute("aria-valuenow")).toBe("400");
    expect((container.querySelector(".chat-files") as HTMLElement).style.getPropertyValue("--tree-w")).toBe("400px");
    expect(localStorage.getItem("meowo-file-tree-width")).toBe("400");
  });
});

function ChangesHarness({ summary: sum = summary, live = false }: { summary?: GitDiffSummaryDto; live?: boolean }) {
  if (!live) {
    vi.mocked(invoke).mockImplementation(async (command: string) => (command === "git_file_diff" ? { path: "src/a.ts", status: "M", diff: DIFF, truncated: false } : []));
  }
  return (
    <ChangesView cwd="C:
epo" summary={sum} comments={[]} touchedPaths={[]} turnTouchedPaths={[]}
      onAddComment={() => {}} onRemoveComment={() => {}} escOverrideRef={{ current: null }} live={live} />
  );
}


