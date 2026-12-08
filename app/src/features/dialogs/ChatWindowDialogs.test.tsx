import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";

vi.mock("../../views/chat/ImageAnnotator", () => ({
  ImageAnnotator: ({ path, onClose }: { path: string; onClose: () => void }) => <button data-testid="annotation" data-path={path} onClick={onClose} />,
}));
vi.mock("../../views/chat/ModelPicker", () => ({
  ModelPicker: ({ current, onClose }: { current?: string; onClose: () => void }) => <button data-testid="model-market" data-current={current} onClick={onClose} />,
}));
vi.mock("../../views/chat/WindowModals", () => ({
  RenameModal: ({ initial, onClose }: { initial: string; onClose: () => void }) => <button data-testid="rename" data-initial={initial} onClick={onClose} />,
  QuickSwitcher: ({ activeId, onClose }: { activeId: number; onClose: () => void }) => <button data-testid="quick-switcher" data-active={activeId} onClick={onClose} />,
  ShortcutSheet: ({ onClose }: { onClose: () => void }) => <button data-testid="shortcuts" onClick={onClose} />,
}));

import { ChatWindowDialogs, type ChatWindowDialogsProps } from "./ChatWindowDialogs";

afterEach(cleanup);

describe("对话窗弹窗挂载", () => {
  it("未打开时不挂五类弹窗", () => {
    const { container } = render(<ChatWindowDialogs annotation={null} rename={null} quickSwitcher={null} shortcuts={null} modelMarket={null} />);
    expect(container.childNodes).toHaveLength(0);
  });

  it("五类弹窗按各自 props 挂载，关闭仍走原回调", () => {
    const onClose = vi.fn();
    const props: ChatWindowDialogsProps = {
      annotation: { path: "image.png", onDone: vi.fn(), onClose },
      rename: { initial: "旧标题", onSubmit: vi.fn(), onClose, t: zhForTest },
      quickSwitcher: { activeId: 7, commands: [], onPick: vi.fn(), onCommand: vi.fn(), onClose },
      shortcuts: { onClose },
      modelMarket: { items: [], current: "model-a", onSelect: vi.fn(), onClose },
    };
    render(<ChatWindowDialogs {...props} />);
    expect(screen.getByTestId("annotation").getAttribute("data-path")).toBe("image.png");
    expect(screen.getByTestId("rename").getAttribute("data-initial")).toBe("旧标题");
    expect(screen.getByTestId("quick-switcher").getAttribute("data-active")).toBe("7");
    expect(screen.getByTestId("model-market").getAttribute("data-current")).toBe("model-a");
    for (const id of ["annotation", "rename", "quick-switcher", "shortcuts", "model-market"]) {
      fireEvent.click(screen.getByTestId(id));
    }
    expect(onClose).toHaveBeenCalledTimes(5);
  });
});

const zhForTest = { chat: {} } as never;
