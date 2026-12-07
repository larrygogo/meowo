// 会话级状态的登记扩展与各模块的登记：初值给函数时每次归零都是新的一份、自定义归零动作、
// 不传 scope 的调用方照旧是普通状态；侧问卡、斜杠/@ 补全、附件提示、审批卡、吸底与未读在 scope.reset() 时回到初值。
import { act, renderHook } from "@testing-library/react";
import { createRef, useRef } from "react";
import { describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/event", () => ({ listen: () => Promise.resolve(() => {}) }));
vi.mock("../../api", async (importActual) => ({
  ...(await importActual<typeof import("../../api")>()),
  registerApprovalConsumer: () => Promise.resolve(),
  unregisterApprovalConsumer: () => Promise.resolve(),
  pendingInteraction: () => Promise.resolve({ approval: null, question: null, requests: [] }),
  awaitingInteractionSessions: () => Promise.resolve([]),
}));

const { NO_SESSION_SCOPE, useSessionReset, useSessionScope, useSessionState } = await import("./sessionScope");
const { useSideQuestions } = await import("../../features/sideQuestion/useSideQuestions");
const { useAtFileCompletion, useSlashCompletion } = await import("./composerCompletion");
const { useStickToBottom } = await import("./useStickToBottom");
const { useApprovalChannel } = await import("./useApprovalChannel");
const { useComposerAttachments } = await import("../../features/composer/useComposerAttachments");

describe("sessionScope 的登记扩展", () => {
  it("初值给函数：每次归零都取一份新的（同原先 setXxx([])），下游按引用比较的依赖照旧会变", () => {
    const { result } = renderHook(() => {
      const scope = useSessionScope();
      const [list, setList] = useSessionState<string[]>(scope, () => []);
      return { scope, list, setList };
    });
    const first = result.current.list;
    expect(first).toEqual([]);
    act(() => result.current.scope.reset());
    expect(result.current.list).toEqual([]);
    expect(result.current.list).not.toBe(first);
    act(() => result.current.setList(["a"]));
    act(() => result.current.scope.reset());
    expect(result.current.list).toEqual([]);
  });

  it("初值给值：归零回到同一个值（原有行为）", () => {
    const { result } = renderHook(() => {
      const scope = useSessionScope();
      const [flag, setFlag] = useSessionState(scope, false);
      return { scope, flag, setFlag };
    });
    act(() => result.current.setFlag(true));
    act(() => result.current.scope.reset());
    expect(result.current.flag).toBe(false);
  });

  it("useSessionReset 登记自定义归零动作，按最近一次渲染的那份执行", () => {
    const calls: number[] = [];
    const { result, rerender } = renderHook(({ n }) => {
      const scope = useSessionScope();
      useSessionReset(scope, () => calls.push(n));
      return scope;
    }, { initialProps: { n: 1 } });
    rerender({ n: 2 });
    act(() => result.current.reset());
    expect(calls).toEqual([2]);
  });

  it("NO_SESSION_SCOPE：不登记，状态照旧是普通状态", () => {
    const { result } = renderHook(() => {
      const [value, setValue] = useSessionState(NO_SESSION_SCOPE, 0);
      return { value, setValue };
    });
    act(() => result.current.setValue(3));
    act(() => NO_SESSION_SCOPE.reset());
    expect(result.current.value).toBe(3);
  });
});

describe("各模块登记在 scope 上的状态", () => {
  it("侧问卡：换会话清空；不传 scope 时只有 clear 能清", () => {
    const scoped = renderHook(() => {
      const scope = useSessionScope();
      return { scope, side: useSideQuestions(scope) };
    });
    act(() => { scoped.result.current.side.start("问一句"); });
    expect(scoped.result.current.side.answers).toHaveLength(1);
    act(() => scoped.result.current.scope.reset());
    expect(scoped.result.current.side.answers).toEqual([]);

    const plain = renderHook(() => useSideQuestions());
    act(() => { plain.result.current.start("问一句"); });
    act(() => NO_SESSION_SCOPE.reset());
    expect(plain.result.current.answers).toHaveLength(1);
    act(() => plain.result.current.clear());
    expect(plain.result.current.answers).toEqual([]);
  });

  it("斜杠补全：高亮项与「本次已收起」回到初值；@ 补全的查询与候选回到初值", () => {
    const { result } = renderHook(() => {
      const scope = useSessionScope();
      const slash = useSlashCompletion("/", [{ name: "/a" }, { name: "/b" }], undefined, scope);
      const at = useAtFileCompletion({ cwd: null, prompt: "x", setPrompt: () => {}, promptInputRef: createRef<HTMLTextAreaElement>(), scope });
      return { scope, slash, at };
    });
    act(() => { result.current.slash.setSlashIndex(1); result.current.slash.setSlashDismissed(true); result.current.at.setAtQuery("src"); });
    expect(result.current.slash.slashDismissed).toBe(true);
    act(() => result.current.scope.reset());
    expect(result.current.slash.slashIndex).toBe(0);
    expect(result.current.slash.slashDismissed).toBe(false);
    expect(result.current.at.atQuery).toBeNull();
    expect(result.current.at.atFiles).toEqual([]);
  });

  it("吸底与未读：传了 scope 由 reset 复位（跟随最新、未读快照清掉、「回到最新」收起）", () => {
    const { result } = renderHook(() => {
      const scope = useSessionScope();
      const scrollRef = useRef<HTMLDivElement>(null);
      return { scope, stick: useStickToBottom({ scrollRef, visible: false, timelineItems: [], contentCount: 0, scope }) };
    });
    act(() => {
      result.current.stick.followRef.current = false;
      result.current.stick.awayCountRef.current = 4;
      result.current.stick.setAtBottom(false);
    });
    act(() => result.current.scope.reset());
    expect(result.current.stick.followRef.current).toBe(true);
    expect(result.current.stick.awayCountRef.current).toBeNull();
    expect(result.current.stick.atBottom).toBe(true);
  });

  it("审批卡与「broker 接管了审批」回到初值；待授权徽标集合不归 scope（resetTo 按 id 摘除）", () => {
    const { result } = renderHook(() => {
      const scope = useSessionScope();
      const channel = useApprovalChannel({
        sessionId: 0, activeSessionRef: { current: 0 }, viewRef: { current: "chat" }, setView: () => {}, setSendError: () => {}, scope,
      });
      return { scope, channel };
    });
    act(() => {
      result.current.channel.setApproval({ requestId: "r1" } as never);
      result.current.channel.setBrokerOwnsReview(true);
      result.current.channel.setApprovalAwaitingIds(new Set([5]));
    });
    act(() => result.current.scope.reset());
    expect(result.current.channel.approval).toBeNull();
    expect(result.current.channel.brokerOwnsReview).toBe(false);
    expect([...result.current.channel.approvalAwaitingIds]).toEqual([5]);
  });

  it("附件提示回到空；残图拦截不归 scope（resetTo 按新会话带值写）", () => {
    const t = { locale: "zh" } as never;
    const { result } = renderHook(() => {
      const scope = useSessionScope();
      const files = useComposerAttachments({
        sessionId: 1, t, setAttachments: () => {}, attachmentsRef: { current: [] }, promptRef: { current: "" }, setPrompt: () => {},
        promptInputRef: createRef<HTMLTextAreaElement>(), isCurrentOperation: () => true, claimedRef: { current: null },
        mountedRef: { current: true }, activeSessionRef: { current: 1 }, partialImageDraftsRef: { current: new Set() }, scope,
      });
      return { scope, files };
    });
    act(() => { result.current.files.setAttachmentNotice("超了"); result.current.files.setImageDraftBlocked(true); });
    act(() => result.current.scope.reset());
    expect(result.current.files.attachmentNotice).toBe("");
    expect(result.current.files.imageDraftBlocked).toBe(true);
  });
});
