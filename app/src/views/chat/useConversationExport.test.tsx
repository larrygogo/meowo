import { renderHook, act } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import type { ReactNode } from "react";
import { bootI18n, I18nProvider } from "../../i18n";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn(() => Promise.resolve(null)) }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
const { save } = vi.hoisted(() => ({ save: vi.fn() }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ save }));
vi.mock("../../remoteMode", async (importOriginal) => ({ ...(await importOriginal<typeof import("../../remoteMode")>()), remoteUi: () => true }));

import { useConversationExport } from "./useConversationExport";

const wrapper = ({ children }: { children: ReactNode }) => <I18nProvider>{children}</I18nProvider>;

describe("useConversationExport（手机端）", () => {
  // 字典按需加载（i18n/index.tsx）：jsdom 的 navigator.language 是 en-US，与各窗口入口一样先把字典取到手。
  beforeAll(() => bootI18n());
  afterEach(() => vi.restoreAllMocks());

  /** 手机上导出走浏览器下载：不弹宿主保存框、不调宿主写文件（远程拒绝项），文件落在手机里。 */
  it("导出改为浏览器下载，不碰宿主", async () => {
    const createUrl = vi.fn(() => "blob:test");
    Object.assign(URL, { createObjectURL: createUrl, revokeObjectURL: vi.fn() });
    const clicked: HTMLAnchorElement[] = [];
    vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (this: HTMLAnchorElement) {
      clicked.push(this);
    });
    const onNotice = vi.fn();
    const { result } = renderHook(() => useConversationExport({
      items: [{ type: "user_text", text: "你好" } as never],
      title: "排查: 登录/超时",
      provider: null,
      agents: null,
      onNotice,
      onError: vi.fn(),
    }), { wrapper });
    await act(() => result.current.exportConversation());
    expect(clicked).toHaveLength(1);
    // 文件名去掉了不能用的字符。
    expect(clicked[0].download).toBe("排查  登录 超时.md");
    expect(clicked[0].href).toBe("blob:test");
    expect(createUrl).toHaveBeenCalledTimes(1);
    expect(save).not.toHaveBeenCalled();
    expect(invoke.mock.calls.some((call) => (call as unknown[])[0] === "export_text_file")).toBe(false);
    expect(onNotice).toHaveBeenCalledTimes(1);
  });

  // 对话会话「清空」是另开一条会话接在后面（clear_chat_context_blocking + supersede_session）。外壳的 items 里还有
  // 前序段，但对话页只画当前会话；导出跟画面走（decisions 2026-12-03 第五期「导出口径」）：不带清空前的内容，
  // 刚清空还没说话时菜单不给导出。
  it("对话会话：导出只取画面上的当前会话，不带清空前的前序段", async () => {
    const createUrl = vi.fn(() => "blob:test");
    Object.assign(URL, { createObjectURL: createUrl, revokeObjectURL: vi.fn() });
    let blob: Blob | null = null;
    vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => {});
    vi.spyOn(globalThis, "Blob").mockImplementation(((parts: BlobPart[]) => {
      blob = { text: () => Promise.resolve(parts.join("")) } as Blob;
      return blob;
    }) as never);
    const prefix = [{ type: "user_text", text: "清空前说的话" }, { type: "assistant_text", text: "清空前的回答" }] as never[];
    const empty = renderHook(() => useConversationExport({
      items: prefix, conversation: { lines: [], hasContent: false },
      title: "会话", provider: null, agents: null, onNotice: vi.fn(), onError: vi.fn(),
    }), { wrapper });
    expect(empty.result.current.hasContent).toBe(false);
    expect(empty.result.current.hasFinalAnswer).toBe(false);
    const after = renderHook(() => useConversationExport({
      items: prefix, conversation: { lines: [{ role: "user", text: "新问题" }, { role: "agent", text: "新回答" }], hasContent: true },
      title: "会话", provider: null, agents: null, onNotice: vi.fn(), onError: vi.fn(),
    }), { wrapper });
    expect(after.result.current.hasContent).toBe(true);
    await act(() => after.result.current.exportConversation());
    const text = await (blob as unknown as Blob).text();
    expect(text).toContain("新问题");
    expect(text).toContain("新回答");
    expect(text).not.toContain("清空前");
  });
});
