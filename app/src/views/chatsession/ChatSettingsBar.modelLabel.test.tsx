import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { zh } from "../../i18n/zh";
import { chatUi } from "../../test/agents";
import type { MutableRefObject } from "react";
import { ChatSettingsBar } from "./ChatSettingsBar";
import type { ChatSettings } from "./useChatSettings";

afterEach(cleanup);

const buttonRef = (): MutableRefObject<HTMLButtonElement | null> => ({ current: null });

function settings(modelLabel: string): ChatSettings {
  return {
    dimensions: [],
    modeControls: [],
    states: [],
    permissionOption: null,
    switchable: [],
    dynamicModeChoices: [],
    models: [],
    effortMenu: null,
    shownEffort: null,
    currentModelId: null,
    modelLabel,
    pickModel: () => {},
    pickEffort: () => {},
    settings: { applying: false },
  } as unknown as ChatSettings;
}

describe("ChatSettingsBar 模型展示名", () => {
  it("回合中选模型仍交给原切换流程，菜单不显示排队和缓存提示", () => {
    const pickModel = vi.fn();
    render(<ChatSettingsBar
      settings={{ ...settings("O3"), models: [{ id: "o3", label: "O3" }, { id: "o4", label: "O4" }], pickModel }}
      history={null} chatUi={chatUi("codex")} tone="running" agentName="Codex"
      disabled={false} sending={false} phone={false}
      modelButtonRef={buttonRef()} permissionButtonRef={buttonRef()} />);
    fireEvent.click(screen.getByRole("button", { name: zh.chat.switchModel }));
    expect(screen.queryByText(zh.chat.availability.queuedAfterTurn)).toBeNull();
    expect(screen.queryByText(zh.chat.modelCacheHint)).toBeNull();
    fireEvent.click(screen.getByRole("menuitem", { name: "O4" }));
    expect(pickModel).toHaveBeenCalledExactlyOnceWith("o4");
  });

  it.each([
    ["gpt-6.3-astra", "GPT-6.3-Astra"],
    ["claude-opus-5-5", "Claude Opus 5.5"],
  ])("远程快照只有模型 ID 时仍显示 %s 的正式名称", (raw, expected) => {
    render(
      <ChatSettingsBar
        settings={settings(raw)}
        history={null}
        chatUi={null}
        tone={null}
        agentName={null}
        disabled={false}
        sending={false}
        phone
        modelButtonRef={buttonRef()}
        permissionButtonRef={buttonRef()}
      />,
    );
    expect(screen.getByText(expected)).toBeTruthy();
    expect(screen.queryByText(raw)).toBeNull();
  });
});
