// 手机 CLI 整页画面：后端给得出带颜色的整屏就交给 xterm 画（2026-12-04 用户问「我们做的这个终端有颜色吗」），
// 给不出时退回纯文字。
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { RemoteTerminalKeys } from "./RemoteTerminalKeys";

const terms = vi.hoisted(() => [] as { cols: number; rows: number; writes: string[]; resize: (c: number, r: number) => void }[]);
vi.mock("@xterm/xterm", () => ({
  Terminal: class {
    cols = 80;
    rows = 24;
    writes: string[] = [];
    constructor() { terms.push(this); }
    open = vi.fn();
    dispose = vi.fn();
    write(data: string) { this.writes.push(data); }
    resize(cols: number, rows: number) { this.cols = cols; this.rows = rows; }
  },
}));
vi.mock("@xterm/xterm/css/xterm.css", () => ({}));

const api = vi.hoisted(() => ({
  painted: vi.fn(),
  screen: vi.fn(),
}));
vi.mock("../../api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../api")>()),
  managedTerminalPainted: api.painted,
  managedTerminalScreen: api.screen,
  fitRemoteTerminal: vi.fn(async () => {}),
  writeManagedTerminal: vi.fn(async () => {}),
}));

afterEach(() => {
  cleanup();
  terms.length = 0;
  api.painted.mockReset();
  api.screen.mockReset();
});

describe("手机 CLI 整页画面", () => {
  it("带颜色的整屏写进 xterm，尺寸跟终端一致，画面没变不重写", async () => {
    const frame = { cols: 42, rows: 18, data: "\x1b[H\x1b[J\x1b[32;1mok\x1b[m" };
    api.painted.mockResolvedValue(frame);
    render(<RemoteTerminalKeys sessionId={7} full />);
    await waitFor(() => expect(terms[0]?.writes).toEqual([frame.data]));
    expect([terms[0].cols, terms[0].rows]).toEqual([42, 18]);
    expect(api.screen).not.toHaveBeenCalled();
    // 下一拍同一屏：不重写（每次整屏重画会闪）。
    await new Promise((r) => setTimeout(r, 1000));
    expect(api.painted.mock.calls.length).toBeGreaterThan(1);
    expect(terms[0].writes).toHaveLength(1);
    expect(terms).toHaveLength(1);
  });

  it("后端给不出带样式的整屏时退回纯文字", async () => {
    api.painted.mockResolvedValue(null);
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
});
