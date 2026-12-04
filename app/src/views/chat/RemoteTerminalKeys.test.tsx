// 手机 CLI 整页画面：后端给得出带颜色的整屏就交给 xterm 画（2026-12-04 用户问「我们做的这个终端有颜色吗」），
// 之后只接新输出、能往上翻（同日：终端在手机上无法滚动）；给不出时退回纯文字。草稿按会话存（同日：
// 每个会话的终端还是对话页面状态单独保存）。
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { RemoteTerminalKeys } from "./RemoteTerminalKeys";

type FakeTerm = { cols: number; rows: number; writes: (string | Uint8Array)[]; resets: number };
const terms = vi.hoisted(() => [] as FakeTerm[]);
vi.mock("@xterm/xterm", () => ({
  Terminal: class {
    cols = 80;
    rows = 24;
    writes: (string | Uint8Array)[] = [];
    resets = 0;
    constructor() { terms.push(this); }
    open = vi.fn();
    dispose = vi.fn();
    scrollLines = vi.fn();
    reset() { this.resets += 1; }
    write(data: string | Uint8Array) { this.writes.push(data); }
    resize(cols: number, rows: number) { this.cols = cols; this.rows = rows; }
  },
}));
vi.mock("@xterm/xterm/css/xterm.css", () => ({}));

const api = vi.hoisted(() => ({
  painted: vi.fn(),
  screen: vi.fn(),
  snapshot: vi.fn(),
}));
vi.mock("../../api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../api")>()),
  managedTerminalPainted: api.painted,
  managedTerminalScreen: api.screen,
  managedTerminalSnapshot: api.snapshot,
  fitRemoteTerminal: vi.fn(async () => {}),
  writeManagedTerminal: vi.fn(async () => {}),
}));

const text = (data: string | Uint8Array | undefined) => (typeof data === "string" ? data : new TextDecoder().decode(data));
const snap = (over: Record<string, unknown>) => ({
  sessionId: 7, active: true, managed: true, data: "", startOffset: 0, endOffset: 0, exited: false, exitCode: null,
  exitTail: null, cols: 42, rows: 18, modes: [], externalViewers: false, exitUnexpected: false, ...over,
});
const tick = () => new Promise((r) => setTimeout(r, 1000));

afterEach(() => {
  cleanup();
  terms.length = 0;
  api.painted.mockReset();
  api.screen.mockReset();
  api.snapshot.mockReset();
  localStorage.clear();
});

describe("手机 CLI 整页画面", () => {
  it("先写电脑上留着的输出当回看区、再盖一屏带颜色的整屏，之后只接新输出", async () => {
    const frame = { cols: 42, rows: 18, data: "\x1b[H\x1b[J\x1b[32;1mok\x1b[m", end: 10 };
    api.painted.mockResolvedValue(frame);
    api.snapshot.mockImplementation(async (_id: number, since?: number) => (since === undefined
      ? snap({ data: btoa("old lines"), startOffset: 0, endOffset: 9 })
      : since === 10
        ? snap({ data: btoa("more!"), startOffset: 10, endOffset: 15 })
        : snap({ startOffset: since, endOffset: since })));
    render(<RemoteTerminalKeys sessionId={7} full />);
    await waitFor(() => expect(terms[0]?.writes.length).toBe(2));
    expect(text(terms[0].writes[0])).toBe("old lines");
    expect(terms[0].writes[1]).toBe(frame.data);
    expect([terms[0].cols, terms[0].rows]).toEqual([42, 18]);
    await waitFor(() => expect(terms[0].writes.length).toBe(3), { timeout: 2000 });
    expect(text(terms[0].writes[2])).toBe("more!");
    // 没有新输出：不重写，也不重新对齐。
    await tick();
    expect(terms[0].writes).toHaveLength(3);
    expect(terms[0].resets).toBe(1);
    expect(api.screen).not.toHaveBeenCalled();
  });

  it("终端尺寸变了就重新对齐（整屏重来）", async () => {
    api.painted.mockResolvedValue({ cols: 42, rows: 18, data: "A", end: 4 });
    let resized = false;
    api.snapshot.mockImplementation(async (_id: number, since?: number) => {
      if (since === undefined) return snap({ data: "", endOffset: 4 });
      if (!resized) { resized = true; return snap({ startOffset: since, endOffset: since, cols: 50 }); }
      return snap({ startOffset: since, endOffset: since });
    });
    render(<RemoteTerminalKeys sessionId={7} full />);
    await waitFor(() => expect(terms[0]?.resets).toBe(2), { timeout: 2500 });
  });

  it("后端给不出带样式的整屏时退回纯文字", async () => {
    api.painted.mockResolvedValue(null);
    api.snapshot.mockResolvedValue(snap({}));
    api.screen.mockResolvedValue(["", " ❯ 纯文字画面", ""]);
    render(<RemoteTerminalKeys sessionId={8} full />);
    expect(await screen.findByText(/纯文字画面/)).toBeTruthy();
    expect(terms).toHaveLength(0);
  });

  it("卡片里的兜底小窗只取文字", async () => {
    api.screen.mockResolvedValue(["选项 1"]);
    render(<RemoteTerminalKeys sessionId={9} />);
    expect(await screen.findByText(/选项 1/)).toBeTruthy();
    expect(api.painted).not.toHaveBeenCalled();
  });

  it("没发出去的字按会话留着，不带到别的会话", async () => {
    api.painted.mockResolvedValue(null);
    api.snapshot.mockResolvedValue(snap({}));
    api.screen.mockResolvedValue([""]);
    const first = render(<RemoteTerminalKeys sessionId={31} full />);
    fireEvent.change(screen.getByPlaceholderText("输入文字，发送到终端"), { target: { value: "写了一半" } });
    first.unmount();
    const other = render(<RemoteTerminalKeys sessionId={32} full />);
    expect((screen.getByPlaceholderText("输入文字，发送到终端") as HTMLInputElement).value).toBe("");
    other.unmount();
    render(<RemoteTerminalKeys sessionId={31} full />);
    expect((screen.getByPlaceholderText("输入文字，发送到终端") as HTMLInputElement).value).toBe("写了一半");
  });
});
