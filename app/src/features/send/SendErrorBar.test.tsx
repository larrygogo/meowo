// 输入框的圆钮（SendButtons）与提示条（SendErrorBar）：桌面与手机两种形态的渲染、出口按钮的回调，
// 以及手机就地按键面板的开合（useRemoteKeysToggle）跟着 ChatWindow 活、不随提示条卸载丢掉。
// 终端画面与按键（RemoteTerminalKeys）换成占位。
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { createRef } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { zh } from "../../i18n/zh";
import type { CardLock } from "../../views/chat/composerCardLock";
import type { SendButtonsProps } from "./SendButtons";
import type { SendErrorBarProps } from "./SendErrorBar";

const remote = vi.hoisted(() => ({ on: false }));
vi.mock("../../remoteMode", async (importActual) => ({
  ...(await importActual<typeof import("../../remoteMode")>()),
  remoteUi: () => remote.on,
}));
vi.mock("../../views/chat/RemoteTerminalKeys", () => ({
  RemoteTerminalKeys: ({ sessionId }: { sessionId: number }) => <div data-testid="remote-keys" data-session={sessionId} />,
}));

const { SendButtons } = await import("./SendButtons");
const { SendErrorBar, TERMINAL_WAIT_NOTICE_S, useRemoteKeysToggle } = await import("./SendErrorBar");

const NO_LOCK: CardLock = { send: false, controls: false, reason: null };

afterEach(() => { cleanup(); remote.on = false; });

describe("SendButtons", () => {
  function renderButtons(overrides: Partial<SendButtonsProps> = {}) {
    const props: SendButtonsProps = {
      send: { interrupting: false, sendInterrupt: vi.fn(), sendPrompt: vi.fn(async () => {}) },
      composer: { prompt: "", attachments: [] },
      sending: false,
      canInterrupt: false,
      hasDraft: false,
      stopMode: false,
      cardLock: NO_LOCK,
      composerDisabled: false,
      promptInputRef: createRef<HTMLTextAreaElement>(),
      t: zh,
      ...overrides,
    };
    return { ...render(<><textarea ref={props.promptInputRef} /><SendButtons {...props} /></>), props };
  }

  it("桌面停止态：只有主圆钮，带快捷键提示；按下先把焦点交给输入框再中断", () => {
    const { props } = renderButtons({ canInterrupt: true, stopMode: true });
    const buttons = screen.getAllByRole("button");
    expect(buttons).toHaveLength(1);
    expect(buttons[0].getAttribute("aria-label")).toBe(zh.chat.interruptNow);
    expect(buttons[0].getAttribute("data-tip")).toBe(zh.chat.interruptNowTip);
    fireEvent.click(buttons[0]);
    expect(props.send.sendInterrupt).toHaveBeenCalledTimes(1);
    expect(document.activeElement).toBe(props.promptInputRef.current);
  });

  it("桌面回合在跑且有草稿：主圆钮是发送，提示 Ctrl+Enter 打断并发送；不出第二颗停止钮", () => {
    const { props } = renderButtons({ canInterrupt: true, hasDraft: true, composer: { prompt: "hi", attachments: [] } });
    expect(screen.getAllByRole("button")).toHaveLength(1);
    const send = screen.getByRole("button", { name: zh.chat.send });
    expect(send.getAttribute("data-tip")).toBe(zh.chat.interruptAndSendTip);
    fireEvent.click(send);
    expect(props.send.sendPrompt).toHaveBeenCalledTimes(1);
  });

  it("卡片拦着发送：提示卡片那一句，按钮 aria-disabled", () => {
    renderButtons({ composer: { prompt: "hi", attachments: [] }, hasDraft: true, cardLock: { send: true, controls: true, reason: "approval" } });
    const send = screen.getByRole("button", { name: zh.chat.send });
    expect(send.getAttribute("data-tip")).toBe(zh.chat.cardLockApproval);
    expect(send.getAttribute("aria-disabled")).toBe("true");
  });

  it("手机回合在跑且有草稿：多一颗停止钮，按下中断；主圆钮发送、不挂提示", () => {
    remote.on = true;
    const { props } = renderButtons({ canInterrupt: true, hasDraft: true, composer: { prompt: "hi", attachments: [] } });
    const buttons = screen.getAllByRole("button");
    expect(buttons).toHaveLength(2);
    expect(buttons[0].className).toBe("chat-send-button is-stop chat-stop-secondary");
    fireEvent.click(buttons[0]);
    expect(props.send.sendInterrupt).toHaveBeenCalledTimes(1);
    expect(buttons[1].hasAttribute("data-tip")).toBe(false);
    fireEvent.click(buttons[1]);
    expect(props.send.sendPrompt).toHaveBeenCalledTimes(1);
  });

  it("手机停止态：按下中断，不去抢输入框焦点", () => {
    remote.on = true;
    const { props } = renderButtons({ canInterrupt: true, stopMode: true });
    fireEvent.click(screen.getByRole("button", { name: zh.chat.interruptNow }));
    expect(props.send.sendInterrupt).toHaveBeenCalledTimes(1);
    expect(document.activeElement).not.toBe(props.promptInputRef.current);
  });
});

describe("SendErrorBar", () => {
  type Overrides = Partial<Omit<SendErrorBarProps, "remoteKeys">>;
  function baseProps(overrides: Overrides): Omit<SendErrorBarProps, "remoteKeys"> {
    return {
      sessionId: 3,
      sendError: "",
      sendErrorExit: null,
      setSendError: vi.fn(),
      sending: false,
      gateShowsError: false,
      terminalAttention: null,
      terminalMenuOpen: false,
      menuWatching: false,
      modelProbing: false,
      modelPicking: false,
      io: { needsTakeover: false, retryRef: { current: null }, takeoverAndRetry: vi.fn(async () => {}), terminalWaitSeconds: null },
      send: { softPromptNotice: false, setSoftPromptNotice: vi.fn() },
      modelMenu: { cancelTerminalMenu: vi.fn(), terminalMenuDone: vi.fn() },
      composerFiles: { imageDraftBlocked: false, clearImageDraftBlock: vi.fn() },
      resumePermissionPicker: null,
      setView: vi.fn(),
      promptInputRef: createRef<HTMLTextAreaElement>(),
      t: zh,
      ...overrides,
    };
  }
  // 装配同 ChatWindow：开合在外层调用 useRemoteKeysToggle，提示条可以单独卸载。
  function Host({ props, shown }: { props: Omit<SendErrorBarProps, "remoteKeys">; shown: boolean }) {
    const remoteKeys = useRemoteKeysToggle();
    return shown ? <SendErrorBar {...props} remoteKeys={remoteKeys} /> : null;
  }
  function renderBar(overrides: Overrides = {}) {
    const props = baseProps(overrides);
    const view = render(<Host props={props} shown />);
    return { ...view, props, rerenderShown: (shown: boolean, next: Overrides = {}) => view.rerender(<Host props={{ ...props, ...next }} shown={shown} />) };
  }

  it("什么都没有时不渲染任何提示条", () => {
    const { container } = renderBar();
    expect(container.innerHTML).toBe("");
  });

  it("普通错误：role=alert 只罩文本，给「收起」，收起清掉错误", () => {
    const { props } = renderBar({ sendError: "写不进去", sendErrorExit: {} });
    expect(screen.getByRole("alert").textContent).toBe("写不进去");
    fireEvent.click(screen.getByRole("button", { name: zh.chat.slashMenuDismiss }));
    expect(props.setSendError).toHaveBeenCalledWith("");
  });

  it("门卡自己在说这条错误：错误条让位", () => {
    const { container } = renderBar({ sendError: "x", gateShowsError: true });
    expect(container.innerHTML).toBe("");
  });

  it("模型菜单开着（桌面）：去终端切终端页，「已在终端完成选择」走 terminalMenuDone", () => {
    const { props } = renderBar({ sendError: "菜单开着", terminalMenuOpen: true });
    fireEvent.click(screen.getByRole("button", { name: zh.chat.goTerminal }));
    expect(props.setView).toHaveBeenCalledWith("terminal");
    fireEvent.click(screen.getByRole("button", { name: zh.chat.terminalMenuCleared }));
    expect(props.modelMenu.terminalMenuDone).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("button", { name: zh.chat.closeTerminalMenu })).toBeNull();
  });

  it("模型菜单开着（手机）：没有去终端，给「关掉菜单」走 cancelTerminalMenu", () => {
    remote.on = true;
    const { props } = renderBar({ sendError: "菜单开着", terminalMenuOpen: true });
    expect(screen.queryByRole("button", { name: zh.chat.goTerminal })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: zh.chat.closeTerminalMenu }));
    expect(props.modelMenu.cancelTerminalMenu).toHaveBeenCalledTimes(1);
  });

  it("残图拦截：「已清理」解除拦截并清错误", () => {
    const { props } = renderBar({ sendError: "残图", composerFiles: { imageDraftBlocked: true, clearImageDraftBlock: vi.fn() } });
    fireEvent.click(screen.getByRole("button", { name: zh.chat.imageDraftCleared }));
    expect(props.composerFiles.clearImageDraftBlock).toHaveBeenCalledTimes(1);
    expect(props.setSendError).toHaveBeenCalledWith("");
  });

  it("要接管：错误被打字清掉也还在，回落到接管原因；按下接管并重放被拒的动作", async () => {
    const retry = vi.fn();
    const takeoverAndRetry = vi.fn(async (run: () => void) => { run(); });
    renderBar({ io: { needsTakeover: true, retryRef: { current: retry }, takeoverAndRetry, terminalWaitSeconds: null } });
    expect(screen.getByRole("alert").textContent).toBe(zh.chat.sendNeedsTakeover);
    fireEvent.click(screen.getByRole("button", { name: zh.chat.terminalTakeover }));
    expect(takeoverAndRetry).toHaveBeenCalledTimes(1);
    expect(retry).toHaveBeenCalledTimes(1);
  });

  it("终端就绪等待：不到阈值不出；到了桌面给去终端，手机给就地按键", () => {
    const io = (s: number) => ({ needsTakeover: false, retryRef: { current: null }, takeoverAndRetry: vi.fn(async () => {}), terminalWaitSeconds: s });
    const { container, unmount } = renderBar({ io: io(TERMINAL_WAIT_NOTICE_S - 1) });
    expect(container.innerHTML).toBe("");
    unmount();
    const desktop = renderBar({ io: io(TERMINAL_WAIT_NOTICE_S) });
    expect(screen.getByText(zh.chat.terminalWaitingReady(TERMINAL_WAIT_NOTICE_S))).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: zh.chat.goTerminal }));
    expect(desktop.props.setView).toHaveBeenCalledWith("terminal");
    desktop.unmount();
    remote.on = true;
    renderBar({ io: io(TERMINAL_WAIT_NOTICE_S) });
    expect(screen.queryByRole("button", { name: zh.chat.goTerminal })).toBeNull();
    const toggle = screen.getByRole("button", { name: zh.chat.remoteOpenKeys });
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByTestId("remote-keys").getAttribute("data-session")).toBe("3");
  });

  it("菜单识别窗口条：静默探测期间不出；用户自己开的菜单给收起（cancelTerminalMenu）", () => {
    const { container, unmount } = renderBar({ menuWatching: true, modelProbing: true });
    expect(container.innerHTML).toBe("");
    unmount();
    const { props } = renderBar({ menuWatching: true });
    expect(screen.getByText(zh.chat.slashMenuOpened)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: zh.chat.slashMenuDismiss }));
    expect(props.modelMenu.cancelTerminalMenu).toHaveBeenCalledTimes(1);
  });

  it("软拦条（手机）：展开按键后收起，软拦与按键面板一起收", () => {
    remote.on = true;
    const send = { softPromptNotice: true, setSoftPromptNotice: vi.fn() };
    renderBar({ send });
    fireEvent.click(screen.getByRole("button", { name: zh.chat.remoteOpenKeys }));
    expect(screen.getByTestId("remote-keys")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: zh.chat.slashMenuDismiss }));
    expect(send.setSoftPromptNotice).toHaveBeenCalledWith(false);
    expect(screen.queryByTestId("remote-keys")).toBeNull();
  });

  it("按键面板的开合挂在装配层：提示条卸载再出现（如切回列表再进会话），开着的仍开着（同改前）", () => {
    remote.on = true;
    const io = { needsTakeover: false, retryRef: { current: null }, takeoverAndRetry: vi.fn(async () => {}), terminalWaitSeconds: TERMINAL_WAIT_NOTICE_S };
    const { rerenderShown } = renderBar({ io });
    fireEvent.click(screen.getByRole("button", { name: zh.chat.remoteOpenKeys }));
    expect(screen.getByTestId("remote-keys")).toBeTruthy();
    rerenderShown(false);
    expect(screen.queryByTestId("remote-keys")).toBeNull();
    rerenderShown(true, { sessionId: 4 });
    expect(screen.getByTestId("remote-keys").getAttribute("data-session")).toBe("4");
  });
});
