import { afterEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, render } from "@testing-library/react";
import { useUpdate } from "./useUpdate";

const mocks = vi.hoisted(() => ({
  enabled: true,
  check: vi.fn(),
  download: vi.fn(),
  listen: vi.fn(async () => () => {}),
}));

vi.mock("./api", () => ({
  getSettings: async () => ({ auto_update_enabled: mocks.enabled }),
  checkUpdate: () => mocks.check(),
  downloadUpdate: () => mocks.download(),
  cancelUpdateDownload: async () => {},
  installDownloadedUpdate: async () => {},
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: mocks.listen,
}));

function Probe() {
  const { status } = useUpdate({ automatic: true, delayMs: 10 });
  return <div data-testid="status">{status}</div>;
}

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  mocks.enabled = true;
  mocks.check.mockReset();
  mocks.download.mockReset();
  mocks.listen.mockReset();
  mocks.listen.mockImplementation(async () => () => {});
});

describe("automatic updater", () => {
  it("默认开启时延迟检查并在发现版本后自动下载", async () => {
    vi.useFakeTimers();
    mocks.check.mockResolvedValue({
      version: "9.9.9",
      body: null,
      downloadState: "available",
    });
    mocks.download.mockResolvedValue("ready");
    render(<Probe />);

    await act(async () => {
      await Promise.resolve();
      await vi.advanceTimersByTimeAsync(10);
    });

    expect(mocks.check).toHaveBeenCalledTimes(1);
    expect(mocks.download).toHaveBeenCalledTimes(1);
  });

  it("关闭自动更新时不进行后台检查或下载", async () => {
    vi.useFakeTimers();
    mocks.enabled = false;
    const view = render(<Probe />);

    await act(async () => {
      await Promise.resolve();
      await vi.advanceTimersByTimeAsync(100);
    });

    expect(mocks.check).not.toHaveBeenCalled();
    expect(mocks.download).not.toHaveBeenCalled();
    // 没检查过就是 unknown，不能谎报 latest（「关于」页会据此显示「已是最新版本」）。
    expect(view.getByTestId("status").textContent).toBe("unknown");
  });

  it("组件卸载早于异步监听注册完成时仍会注销监听", async () => {
    const resolvers: Array<(unlisten: () => void) => void> = [];
    const unlisten = vi.fn();
    mocks.listen.mockImplementation(() => new Promise((resolve) => resolvers.push(resolve)));

    const view = render(<Probe />);
    expect(resolvers).toHaveLength(5);
    view.unmount();

    await act(async () => {
      resolvers.forEach((resolve) => resolve(unlisten));
      await Promise.resolve();
    });

    expect(unlisten).toHaveBeenCalledTimes(5);
  });

  it("只换了更新通道时立即按新通道重查，不等下一轮", async () => {
    vi.useFakeTimers();
    const handlers: Record<string, (e: { payload: unknown }) => void> = {};
    mocks.listen.mockImplementation((async (name: string, fn: (e: { payload: unknown }) => void) => {
      handlers[name] = fn;
      return () => {};
    }) as never);
    mocks.check.mockResolvedValue(null);
    render(<Probe />);
    await act(async () => {
      await Promise.resolve();
      await vi.advanceTimersByTimeAsync(10);
    });
    expect(mocks.check).toHaveBeenCalledTimes(1);

    // 同一通道再推一次设置（改了别的项）：不重查。
    await act(async () => {
      handlers["settings-changed"]({ payload: { auto_update_enabled: true, update_channel: null } });
      await Promise.resolve();
    });
    expect(mocks.check).toHaveBeenCalledTimes(1);

    await act(async () => {
      handlers["settings-changed"]({ payload: { auto_update_enabled: true, update_channel: "beta" } });
      await Promise.resolve();
    });
    expect(mocks.check).toHaveBeenCalledTimes(2);
  });

  it("自动检查的窗口不听回退模式切换：回退只在更新窗口里发生，主窗不跟着重查", async () => {
    const handlers: Record<string, (e: { payload: unknown }) => void> = {};
    mocks.listen.mockImplementation((async (name: string, fn: (e: { payload: unknown }) => void) => {
      handlers[name] = fn;
      return () => {};
    }) as never);
    render(<Probe />);
    await act(async () => {
      await Promise.resolve();
    });
    expect(handlers["update-mode-changed"]).toBeUndefined();
  });

  it("更新窗口（手动模式）收到回退模式切换就重查", async () => {
    const handlers: Record<string, (e: { payload: unknown }) => void> = {};
    mocks.listen.mockImplementation((async (name: string, fn: (e: { payload: unknown }) => void) => {
      handlers[name] = fn;
      return () => {};
    }) as never);
    mocks.check.mockResolvedValue(null);
    function Manual() {
      const { status, rollback } = useUpdate();
      return <div data-testid="status">{status}|{String(rollback)}</div>;
    }
    const view = render(<Manual />);
    await act(async () => {
      await Promise.resolve();
    });
    expect(mocks.check).toHaveBeenCalledTimes(1);
    mocks.check.mockResolvedValue({ version: "0.8.8", body: null, downloadState: "available", rollback: true });
    await act(async () => {
      handlers["update-mode-changed"]({ payload: null });
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(mocks.check).toHaveBeenCalledTimes(2);
    expect(view.getByTestId("status").textContent).toBe("available|true");
  });

  it("自动检查的窗口不理会回退包的下载事件，也不理会 Meowo 自己发的取消", async () => {
    vi.useFakeTimers();
    const handlers: Record<string, (e: { payload: unknown }) => void> = {};
    mocks.listen.mockImplementation((async (name: string, fn: (e: { payload: unknown }) => void) => {
      handlers[name] = fn;
      return () => {};
    }) as never);
    mocks.check.mockResolvedValue(null);
    const view = render(<Probe />);
    await act(async () => {
      await Promise.resolve();
      await vi.advanceTimersByTimeAsync(10);
    });
    expect(view.getByTestId("status").textContent).toBe("latest");
    await act(async () => {
      handlers["update-download-progress"]({ payload: { downloaded: 1, contentLength: 2, rollback: true } });
      handlers["update-download-finished"]({ payload: { version: "0.8.8", rollback: true } });
      handlers["update-download-failed"]({ payload: { message: "x", rollback: true } });
      // 关掉「接收试用版」后检查已经给出 latest，随后到达的取消事件不能把它改回 available。
      handlers["update-download-cancelled"]({ payload: { rollback: false, superseded: true } });
    });
    expect(view.getByTestId("status").textContent).toBe("latest");
    // 普通下载完成照常生效。
    await act(async () => {
      handlers["update-download-finished"]({ payload: { version: "0.9.0", rollback: false } });
    });
    expect(view.getByTestId("status").textContent).toBe("ready");
  });

  it("关掉接收试用版：被 Meowo 取消的下载晚于检查结果返回，也不把「已是最新」改回「发现新版本」", async () => {
    vi.useFakeTimers();
    const handlers: Record<string, (e: { payload: unknown }) => void> = {};
    mocks.listen.mockImplementation((async (name: string, fn: (e: { payload: unknown }) => void) => {
      handlers[name] = fn;
      return () => {};
    }) as never);
    let finishDownload: (v: string) => void = () => {};
    mocks.check.mockResolvedValueOnce({ version: "0.9.0-beta.3", body: null, downloadState: "available" });
    mocks.download.mockImplementation(() => new Promise((r) => { finishDownload = r; }));
    const view = render(<Probe />);
    await act(async () => {
      await Promise.resolve();
      await vi.advanceTimersByTimeAsync(10);
    });
    expect(view.getByTestId("status").textContent).toBe("downloading");
    // 关掉开关：重查走正式通道，结果为空（后端同时取消了下载）。
    mocks.check.mockResolvedValueOnce(null);
    await act(async () => {
      handlers["settings-changed"]({ payload: { auto_update_enabled: true, update_channel: "stable" } });
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(view.getByTestId("status").textContent).toBe("latest");
    await act(async () => {
      finishDownload("superseded");
      await Promise.resolve();
    });
    expect(view.getByTestId("status").textContent).toBe("latest");
  });

  it("更新窗口旁观的下载被 Meowo 取消时重查，不卡在下载中", async () => {
    const handlers: Record<string, (e: { payload: unknown }) => void> = {};
    mocks.listen.mockImplementation((async (name: string, fn: (e: { payload: unknown }) => void) => {
      handlers[name] = fn;
      return () => {};
    }) as never);
    mocks.check.mockResolvedValueOnce({ version: "0.9.0-beta.3", body: null, downloadState: "downloading" });
    function Manual() {
      const { status } = useUpdate();
      return <div data-testid="status">{status}</div>;
    }
    const view = render(<Manual />);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(view.getByTestId("status").textContent).toBe("downloading");
    mocks.check.mockResolvedValueOnce(null);
    await act(async () => {
      handlers["update-download-cancelled"]({ payload: { rollback: false, superseded: true } });
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(mocks.check).toHaveBeenCalledTimes(2);
    expect(view.getByTestId("status").textContent).toBe("latest");
  });
});
