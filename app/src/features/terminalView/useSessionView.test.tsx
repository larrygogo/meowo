import { afterEach, describe, expect, it } from "vitest";
import { act, renderHook } from "@testing-library/react";
import { useSessionView } from "./useSessionView";
import { useSessionScope } from "../../views/chat/sessionScope";

const setRemote = (on: boolean) => { (globalThis as Record<string, unknown>).__MEOWO_REMOTE__ = on || undefined; };
afterEach(() => setRemote(false));

function setup(initial?: Partial<Parameters<typeof useSessionView>[0]>) {
  return renderHook((args: Partial<Parameters<typeof useSessionView>[0]>) => {
    const scope = useSessionScope();
    return { scope, view: useSessionView({ sessionId: 1, scope, hasTerminal: true, cliView: false, ...args }) };
  }, { initialProps: initial });
}

describe("对话 / 终端视图状态", () => {
  it("双向切换并保留实时 ref", () => {
    const { result } = setup();
    expect(result.current.view.view).toBe("chat");
    act(() => result.current.view.setView("terminal"));
    expect(result.current.view.view).toBe("terminal");
    expect(result.current.view.viewRef.current).toBe("terminal");
    expect(result.current.view.terminalMounted).toBe(true);
    act(() => result.current.view.setView("chat"));
    expect(result.current.view.chatShown).toBe(true);
    expect(result.current.view.terminalEverShownRef.current).toBe(true);
  });

  it("远程与无终端会话都不能进入终端", () => {
    setRemote(true);
    const { result } = setup();
    act(() => result.current.view.setView("terminal"));
    expect(result.current.view.view).toBe("chat");
    setRemote(false);
    const desktop = setup({ hasTerminal: false, sessionId: -1 });
    act(() => desktop.result.current.view.setView("terminal"));
    expect(desktop.result.current.view.view).toBe("chat");
  });

  it("CLI 形态在桌面钉终端、在远程钉对话", () => {
    const desktop = setup({ cliView: true });
    expect(desktop.result.current.view.view).toBe("terminal");
    expect(desktop.result.current.view.chatShown).toBe(false);
    setRemote(true);
    const remote = setup({ cliView: true });
    expect(remote.result.current.view.view).toBe("chat");
    expect(remote.result.current.view.chatShown).toBe(false);
  });

  it("切会话归零终端监视，但保留当前视图", () => {
    const { result } = setup();
    act(() => {
      result.current.view.setView("terminal");
      result.current.view.setTerminalMonitorNeeded(true);
    });
    act(() => result.current.scope.reset());
    expect(result.current.view.view).toBe("terminal");
    expect(result.current.view.terminalMonitorNeeded).toBe(false);
    expect(result.current.view.terminalMounted).toBe(true);
  });
});
