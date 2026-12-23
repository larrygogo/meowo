import { cleanup, renderHook, waitFor } from "@testing-library/react";
import { act } from "react";
import { afterEach, expect, it, vi } from "vitest";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

import { zh } from "../../i18n/zh";
import { useModelSources } from "./ModelSources";

afterEach(cleanup);

it("读不出模型清单的 Agent 仍能用默认模型切过去", async () => {
  invoke.mockImplementation((_cmd: string, args: { provider: string }) => Promise.resolve(
    args.provider === "claude" ? [{ id: null, relay: false, name: "", current: true, models: [] }] : []));
  const switcher = {
    provider: "kimi", sessionId: 5, pick: vi.fn(),
    agents: [{ id: "kimi", display_name: "Kimi Code" }, { id: "claude", display_name: "Claude Code" }],
  };
  const { result } = renderHook(() => useModelSources(switcher, [], false));
  act(() => result.current.browse("claude"));
  await waitFor(() => expect(result.current.rows).toEqual([
    { id: "provider:claude", label: zh.chat.switchProviderDefaultModel, group: "Claude Code" },
  ]));
});
