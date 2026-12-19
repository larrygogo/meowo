import { cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import type { ChatHistory } from "../../api";
import { chatUi } from "../../test/agents";
import { useChatSettings } from "./useChatSettings";

const { catalog, request } = vi.hoisted(() => ({ catalog: vi.fn(), request: vi.fn() }));
vi.mock("../../api", () => ({
  agentModels: async () => [],
  agentModelCatalog: catalog,
  sessionLaunchSelections: async () => ({ effort: "high" }),
}));
vi.mock("../chat/useSessionSettings", () => ({ useSessionSettings: () => ({ request, applying: false }) }));
afterEach(() => { cleanup(); vi.clearAllMocks(); });

const opus = { id: "claude-opus-5-5", label: "Claude Opus 5.5", efforts: ["low", "high"], relay: true };
const fable = { ...opus, id: "claude-fable-5-1[1m]", label: "Claude Fable 5 1[1m]" };

function mount(history: Partial<ChatHistory>) {
  catalog.mockResolvedValue([opus, fable]);
  const ui = chatUi("claude");
  return renderHook(() => useChatSettings({
    sessionId: 41, history: history as ChatHistory, chatUi: ui, provider: "claude",
    cwd: null, tone: null, agents: null, setHistory: vi.fn(), setSendError: vi.fn(), moveTo: vi.fn(),
  })).result;
}

it("Claude 历史对话保留模型清单里的思考档，模型只列一次", async () => {
  const result = mount({ model: opus.id });
  await waitFor(() => expect(result.current.models[0]?.id).toBe(opus.id));
  expect(result.current.models.map(m => m.id)).toEqual([opus.id, fable.id]);
  expect(result.current.shownEffort).toBe("high");
  expect(result.current.effortMenu?.levels).toEqual(["low", "high"]);
  result.current.pickEffort("low");
  expect(request).toHaveBeenCalledWith(expect.objectContaining({ model: expect.objectContaining({ id: opus.id, effort: "low" }) }));
});

it("Claude 的 1M 型号只修正显示名，实时清单没有档位时不沿用目录里的旧档位", async () => {
  const models = [{ ...fable, efforts: [] }, { id: "auto[1m]", label: "Auto[1m]", efforts: [] }];
  const result = mount({ acp: true, acpOptions: { model: fable.id, models, efforts: [] } });
  await waitFor(() => expect(result.current.storedSelections.effort).toBe("high"));
  expect(result.current.modelLabel).toBe("Claude Fable 5.1 (1M)");
  expect(result.current.models.map(m => m.label)).toEqual(["Claude Fable 5.1 (1M)", "Auto (1M)"]);
  expect(result.current.effortMenu).toBeNull();
  expect(result.current.shownEffort).toBeNull();
  result.current.pickModel(fable.id);
  expect(request).toHaveBeenCalledWith(expect.objectContaining({ model: expect.objectContaining({ id: fable.id }) }));
});
