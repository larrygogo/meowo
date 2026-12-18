import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { createRef } from "react";
import { zh } from "../../i18n/zh";
import { ComposerInput, type ComposerInputProps } from "./ComposerInput";

const t = zh as never;
const setRemote = (on: boolean) => { (globalThis as Record<string, unknown>).__MEOWO_REMOTE__ = on || undefined; };
afterEach(() => { cleanup(); setRemote(false); });

function setup(change: (props: ComposerInputProps) => void = () => {}) {
  const sendPrompt = vi.fn(async () => {});
  const interruptAndSend = vi.fn(async () => {});
  const interrupt = vi.fn();
  const setArmed = vi.fn();
  const props: ComposerInputProps = {
    composer: { prompt: "", quotes: [], setPrompt: vi.fn(), leaveRecall: vi.fn(), recallKey: () => false } as never,
    completion: { comboboxAria: {}, restartSlash: vi.fn(), trackAtToken: vi.fn(), completionKeyDown: () => false } as never,
    promptInputRef: createRef<HTMLTextAreaElement>(),
    setSendError: vi.fn(), pasteAttachments: vi.fn(async () => {}), disabled: false,
    retiredGate: null, cardLock: { send: false, controls: false, reason: null },
    needsTakeover: false, background: false, running: false, sendMode: "queue",
    canInterrupt: false, hasDraft: false, sendPrompt, interruptAndSend,
    suggestion: null, acceptSuggestion: vi.fn(), chatShown: true,
    approval: { folded: false, canDeny: false, confirmDeny: vi.fn(), deny: vi.fn() },
    stop: { mode: false, interrupting: false, approvalPresent: false, terminalAttentionPresent: false, armed: false, setArmed, interrupt },
    t,
  };
  change(props);
  const view = render(<ComposerInput {...props} />);
  return { props, input: screen.getByRole("combobox"), unmount: view.unmount, sendPrompt, interruptAndSend, interrupt, setArmed };
}

describe("输入框外框", () => {
  it("Enter 发送，Shift+Enter 换行，输入法组字不发送", () => {
    const { input, sendPrompt } = setup();
    fireEvent.keyDown(input, { key: "Enter" });
    expect(sendPrompt).toHaveBeenCalledTimes(1);
    fireEvent.keyDown(input, { key: "Enter", shiftKey: true });
    fireEvent.keyDown(input, { key: "Enter", isComposing: true });
    expect(sendPrompt).toHaveBeenCalledTimes(1);
  });

  it("手机触屏上回车换行不发送，Ctrl+Enter 仍发；电脑上打开远程页照旧回车发送", () => {
    const matchMedia = window.matchMedia;
    try {
      setRemote(true);
      window.matchMedia = ((query: string) => ({ matches: query === "(pointer: coarse)" })) as never;
      const phone = setup();
      expect(phone.input.getAttribute("enterkeyhint")).toBe("enter");
      fireEvent.keyDown(phone.input, { key: "Enter" });
      expect(phone.sendPrompt).not.toHaveBeenCalled();
      fireEvent.keyDown(phone.input, { key: "Enter", ctrlKey: true });
      expect(phone.sendPrompt).toHaveBeenCalledTimes(1);
      phone.unmount();

      window.matchMedia = (() => ({ matches: false })) as never;
      const laptop = setup();
      expect(laptop.input.getAttribute("enterkeyhint")).toBe("send");
      fireEvent.keyDown(laptop.input, { key: "Enter" });
      expect(laptop.sendPrompt).toHaveBeenCalledTimes(1);
    } finally {
      window.matchMedia = matchMedia;
    }
  });

  it("Ctrl+Enter 在有草稿且可中断时走中断后发送", () => {
    const { input, sendPrompt, interruptAndSend, props } = setup((current) => {
      current.canInterrupt = true;
      current.hasDraft = true;
      (current.composer as { prompt: string }).prompt = "草稿";
    });
    expect(props.composer.prompt).toBe("草稿");
    fireEvent.keyDown(input, { key: "Enter", ctrlKey: true });
    expect(interruptAndSend).toHaveBeenCalledTimes(1);
    expect(sendPrompt).not.toHaveBeenCalled();
  });

  it("空框 Esc 两段式中断，不碰审批拒绝", () => {
    const { input, interrupt, setArmed, props } = setup((current) => { current.stop.mode = true; });
    fireEvent.keyDown(input, { key: "Escape" });
    expect(setArmed).toHaveBeenCalledWith(true);
    expect(interrupt).not.toHaveBeenCalled();
    props.stop.armed = true;
    fireEvent.keyDown(input, { key: "Escape" });
    expect(setArmed).toHaveBeenCalledWith(false);
    expect(interrupt).toHaveBeenCalledTimes(1);
  });

  it("桌面、手机和停用会话各用自己的占位文案", () => {
    const desktop = setup();
    expect(desktop.input.getAttribute("placeholder")).toBe(zh.chat.inputPlaceholder);
    desktop.unmount();
    setRemote(true);
    const phone = setup();
    expect(phone.input.getAttribute("placeholder")).toBe(zh.chat.inputPlaceholderRemote);
    phone.unmount();
    const retired = setup((props) => {
      props.retiredGate = { resumable: true } as never;
    });
    expect(retired.input.getAttribute("placeholder")).toBe(zh.chat.managedRetiredInputResumable);
  });
});
