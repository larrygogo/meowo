// 侧问（features/sideQuestion）：卡片状态、识别 `/btw <问题>`、提问流程的先后与切走后的处理、卡片渲染与按钮。
import { act, cleanup, fireEvent, render, renderHook, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { SideQuestion } from "../../generated/contracts/SideQuestion";
import { zh } from "../../i18n/zh";

const remote = vi.hoisted(() => ({ on: false }));
vi.mock("../../remoteMode", async (importActual) => ({
  ...(await importActual<typeof import("../../remoteMode")>()),
  remoteUi: () => remote.on,
}));
const reader = vi.hoisted(() => ({ read: vi.fn() }));
vi.mock("../../views/chat/sideQuestion", async (importActual) => ({
  ...(await importActual<typeof import("../../views/chat/sideQuestion")>()),
  readSideAnswer: reader.read,
}));

const { askSideQuestion, sideQuestionRequest, useSideQuestions } = await import("./useSideQuestions");
const { SideAnswers } = await import("./SideAnswers");

const spec: SideQuestion = {
  command: "/btw", footer_marker: "esc to close", ready_marker: "esc", scroll_input: "\x1b[B", close_input: "\x1b",
} as SideQuestion;

beforeEach(() => {
  remote.on = false;
  reader.read.mockReset();
});
afterEach(() => {
  cleanup();
  document.body.innerHTML = "";
});

describe("卡片状态", () => {
  it("开卡编号递增；读到答案 / 没读到；关掉一张；换会话全清", () => {
    const { result } = renderHook(() => useSideQuestions());
    let first = 0;
    let second = 0;
    act(() => { first = result.current.start("问一"); });
    act(() => { second = result.current.start("问二"); });
    expect(second).toBe(first + 1);
    expect(result.current.answers).toEqual([
      { id: first, question: "问一", answer: null },
      { id: second, question: "问二", answer: null },
    ]);
    act(() => result.current.settle(first, "答一"));
    act(() => result.current.settle(second, null));
    expect(result.current.answers).toEqual([
      { id: first, question: "问一", answer: "答一", failed: false },
      { id: second, question: "问二", answer: "", failed: true },
    ]);
    act(() => result.current.remove(first));
    expect(result.current.answers.map((entry) => entry.id)).toEqual([second]);
    act(() => result.current.clear());
    expect(result.current.answers).toEqual([]);
  });
});

describe("认出侧问", () => {
  it("`<command> <问题>` 才算；带附件、后台会话、插件没声明都不算", () => {
    expect(sideQuestionRequest(spec, "/btw 这是什么", { attachments: 0, background: false })).toEqual({ spec, question: "这是什么" });
    expect(sideQuestionRequest(spec, "/btw 这是什么", { attachments: 1, background: false })).toBeNull();
    expect(sideQuestionRequest(spec, "/btw 这是什么", { attachments: 0, background: true })).toBeNull();
    expect(sideQuestionRequest(null, "/btw 这是什么", { attachments: 0, background: false })).toBeNull();
    expect(sideQuestionRequest(spec, "/btw", { attachments: 0, background: false })).toBeNull();
    expect(sideQuestionRequest(spec, "随便说说", { attachments: 0, background: false })).toBeNull();
  });
});

describe("提问流程", () => {
  function deps(overrides: Partial<Parameters<typeof askSideQuestion>[0]> = {}) {
    const order: string[] = [];
    const side = { start: vi.fn((q: string) => { order.push(`start:${q}`); return 3; }), settle: vi.fn() };
    return {
      order,
      side,
      args: {
        sessionId: 9,
        request: { spec, question: "为什么" },
        side,
        leaveSubagentView: vi.fn(async () => { order.push("leave"); return true; }),
        tidy: vi.fn(async () => { order.push("tidy"); }),
        submit: vi.fn(async (text: string) => { order.push(`submit:${text}`); }),
        onSubmitted: vi.fn(() => { order.push("cleared"); }),
        isCurrent: () => true,
        screen: vi.fn(async () => null),
        write: vi.fn(async () => {}),
        ...overrides,
      },
    };
  }

  it("切回主会话 → 收拾输入框 → 写进终端 → 清草稿 → 挂卡 → 读答案 → 落卡", async () => {
    reader.read.mockResolvedValueOnce("因为如此");
    const { args, order, side } = deps();
    await expect(askSideQuestion(args)).resolves.toBe(true);
    expect(order).toEqual(["leave", "tidy", "submit:/btw 为什么", "cleared", "start:为什么"]);
    expect(reader.read).toHaveBeenCalledWith({ screen: args.screen, write: args.write }, spec);
    expect(side.settle).toHaveBeenCalledWith(3, "因为如此");
  });

  it("没读到时卡片记为失败", async () => {
    reader.read.mockResolvedValueOnce(null);
    const { args, side } = deps();
    await askSideQuestion(args);
    expect(side.settle).toHaveBeenCalledWith(3, null);
  });

  it("切不回主会话：什么都不写", async () => {
    const { args, side } = deps({ leaveSubagentView: vi.fn(async () => false) });
    await expect(askSideQuestion(args)).resolves.toBe(false);
    expect(args.submit).not.toHaveBeenCalled();
    expect(side.start).not.toHaveBeenCalled();
  });

  it("读完时人已切走：不往卡上落答案", async () => {
    reader.read.mockResolvedValueOnce("迟到的答案");
    const { args, side } = deps({ isCurrent: () => false });
    await expect(askSideQuestion(args)).resolves.toBe(false);
    expect(side.start).toHaveBeenCalled();
    expect(side.settle).not.toHaveBeenCalled();
  });
});

describe("侧问卡", () => {
  const input = () => {
    const el = document.createElement("textarea");
    document.body.appendChild(el);
    return { current: el };
  };

  it("没有卡时不渲染", () => {
    const { container } = render(<SideAnswers answers={[]} spec={spec} onRemove={vi.fn()} onRetry={vi.fn()} promptInputRef={input()} />);
    expect(container.innerHTML).toBe("");
  });

  it("正在回答 / 答案 / 没读到三种正文；只有没读到的给「再问一次」", () => {
    render(<SideAnswers
      answers={[
        { id: 1, question: "甲", answer: null },
        { id: 2, question: "乙", answer: "乙的答案", failed: false },
        { id: 3, question: "丙", answer: "", failed: true },
      ]}
      spec={spec}
      onRemove={vi.fn()}
      onRetry={vi.fn()}
      promptInputRef={input()}
    />);
    const bodies = screen.getAllByRole("status");
    expect(bodies.map((body) => body.textContent)).toEqual([zh.chat.sideQuestionAnswering, "乙的答案", zh.chat.sideQuestionFailed]);
    expect(bodies[0].className).toContain("is-muted");
    expect(bodies[1].className).not.toContain("is-muted");
    expect(screen.getAllByRole("button", { name: zh.chat.sideQuestionRetry })).toHaveLength(1);
  });

  it("插件没声明侧问通道时不给「再问一次」", () => {
    render(<SideAnswers answers={[{ id: 3, question: "丙", answer: "", failed: true }]} spec={null} onRemove={vi.fn()} onRetry={vi.fn()} promptInputRef={input()} />);
    expect(screen.queryByRole("button", { name: zh.chat.sideQuestionRetry })).toBeNull();
  });

  it("再问一次：桌面先把焦点给输入框，关掉这张卡，原样重发", () => {
    const ref = input();
    const onRemove = vi.fn();
    const onRetry = vi.fn();
    render(<SideAnswers answers={[{ id: 3, question: "丙", answer: "", failed: true }]} spec={spec} onRemove={onRemove} onRetry={onRetry} promptInputRef={ref} />);
    fireEvent.click(screen.getByRole("button", { name: zh.chat.sideQuestionRetry }));
    expect(document.activeElement).toBe(ref.current);
    expect(onRemove).toHaveBeenCalledWith(3);
    expect(onRetry).toHaveBeenCalledWith("/btw 丙");
  });

  it("手机上再问一次不抢焦点（会弹键盘）", () => {
    remote.on = true;
    const ref = input();
    render(<SideAnswers answers={[{ id: 3, question: "丙", answer: "", failed: true }]} spec={spec} onRemove={vi.fn()} onRetry={vi.fn()} promptInputRef={ref} />);
    fireEvent.click(screen.getByRole("button", { name: zh.chat.sideQuestionRetry }));
    expect(document.activeElement).not.toBe(ref.current);
  });

  it("关闭：焦点交给下一张卡的关闭钮", async () => {
    function Harness() {
      const side = useSideQuestions();
      return <>
        <button type="button" onClick={() => { side.start("一"); side.start("二"); }}>open</button>
        <SideAnswers answers={side.answers} spec={spec} onRemove={side.remove} onRetry={vi.fn()} promptInputRef={input()} />
      </>;
    }
    render(<Harness />);
    fireEvent.click(screen.getByRole("button", { name: "open" }));
    const closes = screen.getAllByRole("button", { name: zh.chat.sideQuestionClose });
    expect(closes).toHaveLength(2);
    closes[0].focus();
    fireEvent.click(closes[0]);
    await act(() => new Promise<void>((resolve) => requestAnimationFrame(() => resolve())));
    const left = screen.getAllByRole("button", { name: zh.chat.sideQuestionClose });
    expect(left).toHaveLength(1);
    expect(document.activeElement).toBe(left[0]);
  });
});
