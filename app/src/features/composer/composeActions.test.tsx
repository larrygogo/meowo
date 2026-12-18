// 输入框底栏插槽（D9/D10）：终端会话与对话会话两个底栏都由贡献项摆放，发送钮固定在末尾。
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render } from "@testing-library/react";
import { createRef } from "react";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(() => Promise.resolve(null)) }));
import { zh } from "../../i18n/zh";
import { ChatComposer } from "../../views/chatsession/ChatComposer";
import { chatSettingsComposeItem, contextMeterComposeItem, modelSelectComposeItem, modeSwitcherComposeItem } from "../modelMode/composeBarItems";
import { chatSendButtonsComposeItem, sendButtonsComposeItem } from "../send/composeBarItems";
import { arrangeSlot } from "../toolbarSlot/fit";
import type { ToolbarItem } from "../toolbarSlot/types";
import { addFilesEntry } from "./addMenuEntries";
import { addMenuComposeItem } from "./composeBarItems";

const t = zh as never;
const setRemote = (on: boolean) => { (globalThis as Record<string, unknown>).__MEOWO_REMOTE__ = on || undefined; };
afterEach(() => { cleanup(); setRemote(false); });

// 摆放只看 group / order / when，render 不会被调用，组件 props 用占位。
const dummy = {} as never;
const add = () => addMenuComposeItem({ phone: false, disabled: false, entries: [addFilesEntry(t, () => {})] });

describe("输入框底栏的摆放", () => {
  it("终端会话：＋、模式、上下文圆环、模型、发送；发送钮贡献得再早也排在末尾", () => {
    const items = arrangeSlot([
      sendButtonsComposeItem(dummy),
      modelSelectComposeItem(dummy),
      contextMeterComposeItem({ show: true, pct: 10, window: null, t }),
      modeSwitcherComposeItem(dummy),
      add(),
    ]);
    expect(items.map((item) => item.id)).toEqual(["add", "mode", "context", "model", "send"]);
  });

  it("对话会话：＋、模式/上下文/模型（一整块）、发送；发送钮排在末尾", () => {
    const items = arrangeSlot([chatSendButtonsComposeItem(dummy), chatSettingsComposeItem(dummy), add()]);
    expect(items.map((item) => item.id)).toEqual(["add", "settings", "send"]);
  });

  it("对话会话的真实底栏 DOM：＋ 在最前，页面贡献的设置居中，手机第二颗停止钮紧挨着主圆钮、主圆钮在最后", () => {
    setRemote(true);
    const settings: ToolbarItem = {
      id: "settings", group: "2_mode", order: 10, when: true, collapse: null,
      render: () => <><button type="button" className="mode-x">模式</button><button type="button" className="model-x">模型</button></>,
    };
    const draft = {
      prompt: "草稿", setPrompt: () => {}, quotes: [], removeQuote: () => {}, setOutgoing: () => {}, attachments: [], inputRef: createRef<HTMLTextAreaElement>(), notice: "",
      pasteFiles: () => {}, chooseFiles: () => {}, removeAttachment: () => {}, annotate: () => {},
    };
    render(<ChatComposer
      draft={draft} slash={null} cwd={null} mention={false} history={[]} placeholder="" disabled={false}
      sending={false} canInterrupt interrupting={false} sendBlocked={null} phone
      onSubmit={() => {}} onInterrupt={() => {}} onInterruptSubmit={() => {}} onEscEmpty={() => false} onTyping={() => {}}
      barItems={[settings]}
    />);
    const bar = document.querySelector(".chat-compose-actions")!;
    // 插槽不加包裹：各项的根元素直接是底栏的子元素（.chat-compose-actions > X 选择器照旧命中）。
    expect([...bar.children].map((el) => el.className)).toEqual([
      "chat-attach-button", "mode-x", "model-x", "chat-send-button is-stop chat-stop-secondary", "chat-send-button",
    ]);
  });
});
