import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { createRef } from "react";
import { zh } from "../../i18n/zh";
import type { ComposerFrameProps } from "./ComposerFrame";

vi.mock("../sessionGate/ComposeGate", () => ({ ComposeGate: () => <div data-testid="gate" /> }));
vi.mock("./SlashMenu", () => ({ SlashMenu: () => <div data-testid="slash" /> }));
vi.mock("./AtMenu", () => ({ AtMenu: () => <div data-testid="at" /> }));
vi.mock("../../views/chat/ReviewBar", () => ({ ReviewBar: () => <div data-testid="review" /> }));
vi.mock("./ComposerAttachmentStrip", () => ({ ComposerAttachmentStrip: () => <div data-testid="attachments" /> }));
vi.mock("./ComposerInput", () => ({ ComposerInput: () => <div data-testid="input" /> }));
vi.mock("./ComposeActions", () => ({ ComposeActions: () => <div data-testid="actions" /> }));
vi.mock("../send/SendErrorBar", () => ({ SendErrorBar: () => <div data-testid="error" /> }));

import { ComposerFrame } from "./ComposerFrame";

afterEach(cleanup);

function setup(dirGone = false, subagent: ComposerFrameProps["subagent"] = { shown: false, name: null, busy: false, onBack: vi.fn() }) {
  const setExpanded = vi.fn();
  const props: ComposerFrameProps = {
    sessionId: 1, composeRef: createRef<HTMLElement>(), dirGone, locked: true, expanded: true,
    setExpanded, promptLong: false, compactChrome: false, showExternalViewerHint: false,
    gates: {} as never, composerGated: false, superseded: false,
    composer: { prompt: "", quotes: [], attachments: [], setPrompt: vi.fn() } as never,
    completion: {} as never, composerFiles: {} as never, review: {} as never,
    settingsNotice: { notice: null, deferred: false, cancel: vi.fn() },
    suggestion: null, running: false, acceptSuggestion: vi.fn(),
    input: { promptInputRef: createRef<HTMLTextAreaElement>() } as never,
    actions: {} as never, errorBar: {} as never,
    subagent,
    nativeDraftMoved: false, dismissNativeDraft: vi.fn(), undoNotice: false, dismissUndo: vi.fn(),
    copyNotice: null, t: zh as never,
  };
  const view = render(<ComposerFrame {...props} />);
  return { ...view, props, setExpanded };
}

describe("输入框外框装配", () => {
  it("footer 接管状态 class，并按原顺序组合门卡、补全、附件、输入、底栏和错误条", () => {
    const { container, setExpanded } = setup();
    const footer = container.querySelector("footer")!;
    expect(footer.className).toBe("chat-compose is-locked is-expanded");
    const ids = [...footer.children].map((node) => node.getAttribute("data-testid") || node.className);
    expect(ids).toEqual([
      "chat-compose-expand", "gate", "slash", "at", "review", "attachments", "input", "actions", "error",
    ]);
    fireEvent.click(screen.getByRole("button", { name: zh.chat.composerCollapse }));
    expect(setExpanded).toHaveBeenCalledTimes(1);
  });

  it("目录已删时只保留门卡，不再挂不能用的输入控件", () => {
    setup(true);
    expect(screen.getByTestId("gate")).toBeTruthy();
    for (const id of ["slash", "at", "review", "attachments", "input", "actions", "error"]) {
      expect(screen.queryByTestId(id)).toBeNull();
    }
  });

  // 子代理没有名字时横幅写「未命名」，不是一对空引号。
  it("终端停在没名字的子代理上：横幅显示「未命名」", () => {
    setup(false, { shown: true, name: null, busy: false, onBack: vi.fn() });
    expect(screen.getByRole("status").textContent).toContain("「未命名」");
  });
});
