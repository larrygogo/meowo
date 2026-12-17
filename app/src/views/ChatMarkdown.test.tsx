import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { ChatMarkdown, tableToMarkdown } from "./ChatMarkdown";

afterEach(() => {
  cleanup();
  try { localStorage.removeItem("meowo-chat-code-wrap"); } catch { /* 无存储 */ }
});

describe("ChatMarkdown 表格", () => {
  /// 复制出来的纯文本要能原样贴回 markdown：表头分隔行、单元格里的竖线转义、换行压平。
  it("表格转 markdown 源", () => {
    render(<ChatMarkdown text={"| 名称 | 说明 |\n| --- | --- |\n| a\\|b | 第一行 |\n| c | d |"} />);
    const table = document.querySelector(".chat-md-table table") as HTMLTableElement;
    expect(tableToMarkdown(table)).toBe("| 名称 | 说明 |\n| --- | --- |\n| a\\|b | 第一行 |\n| c | d |");
    expect(screen.getByRole("button", { name: "复制表格" })).toBeTruthy();
  });
});

describe("ChatMarkdown 引用块复制", () => {
  it("引用块带轻量复制按钮并复制纯文本", async () => {
    const writes: string[] = [];
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText: async (value: string) => { writes.push(value); } },
    });
    render(<ChatMarkdown text={"> 查了 GUI 代码：同步字段正常。\n>\n> 我这边也会把单条新增改成默认启用。"} />);
    expect(document.querySelector(".chat-md-quote blockquote")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "复制" }));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(writes).toHaveLength(1);
    expect(writes[0]).toContain("查了 GUI 代码：同步字段正常。");
    expect(writes[0]).toContain("我这边也会把单条新增改成默认启用。");
  });
});

describe("ChatMarkdown 代码块换行", () => {
  /// 换行钮只在横向溢出时出现；点一次对所有代码块生效（全局偏好），再点关回去。
  it("溢出才给换行钮，开关作用于所有代码块", () => {
    const proto = HTMLElement.prototype;
    const sw = Object.getOwnPropertyDescriptor(proto, "scrollWidth");
    const cw = Object.getOwnPropertyDescriptor(proto, "clientWidth");
    Object.defineProperty(proto, "scrollWidth", { configurable: true, get() { return this.tagName === "PRE" && this.textContent!.length > 20 ? 900 : 100; } });
    Object.defineProperty(proto, "clientWidth", { configurable: true, get() { return this.tagName === "PRE" ? 300 : 0; } });
    try {
      render(<ChatMarkdown text={"```sh\nshort\n```\n\n```sh\na-very-long-command --with --many --flags\n```"} />);
      const blocks = document.querySelectorAll(".chat-md-pre");
      expect(blocks).toHaveLength(2);
      const toggles = screen.getAllByRole("button", { name: "自动换行" });
      expect(toggles).toHaveLength(1);
      fireEvent.click(toggles[0]);
      expect(document.querySelectorAll(".chat-md-pre.is-wrapped")).toHaveLength(2);
      fireEvent.click(screen.getAllByRole("button", { name: "取消换行" })[0]);
      expect(document.querySelectorAll(".chat-md-pre.is-wrapped")).toHaveLength(0);
    } finally {
      if (sw) Object.defineProperty(proto, "scrollWidth", sw); else delete (proto as { scrollWidth?: number }).scrollWidth;
      if (cw) Object.defineProperty(proto, "clientWidth", cw); else delete (proto as { clientWidth?: number }).clientWidth;
    }
  });
});

describe("段尾不留孤字（U2）", () => {
  it("中文段落最后四个字包成一组不折行，文字本身不变", () => {
    const text = "这是一段很长的段落，用来检查消息列宽，而不是把一行拉得很长导致阅读困难。";
    const { container } = render(<ChatMarkdown text={text} />);
    const keep = container.querySelector("p .chat-md-keep");
    expect(keep?.textContent).toBe("读困难。");
    expect(container.querySelector("p")?.textContent).toBe(text);
  });
  it("列表项里的段落同样处理", () => {
    const { container } = render(<ChatMarkdown text={"- 第一项写得比较长一些，看看末尾\n- 第二项也写得比较长，看看末尾的字"} />);
    expect([...container.querySelectorAll("li .chat-md-keep")].map((el) => el.textContent)).toEqual(["看看末尾", "末尾的字"]);
  });
  it("西文、末尾是链接或行内代码、很短的段落不碰", () => {
    const { container } = render(<ChatMarkdown text={"Plain English paragraph that wraps.\n\n结尾是代码 `src/a.ts`\n\n结尾是链接 [文档](https://example.com)\n\n好的。"} />);
    expect(container.querySelector(".chat-md-keep")).toBeNull();
  });
});

describe("行内代码在分隔符后可换行", () => {
  it("路径和长标识符在 / . _ 后插入换行点，文字不变", () => {
    const { container } = render(<ChatMarkdown text={"问题出在 `app/src/chat_image.tsx` 和 `foo` 里"} />);
    const codes = container.querySelectorAll("code");
    expect(codes[0].textContent).toBe("app/src/chat_image.tsx");
    expect(codes[0].querySelectorAll("wbr").length).toBe(4);
    expect(codes[1].textContent).toBe("foo");
    expect(codes[1].querySelectorAll("wbr").length).toBe(0);
  });

  it("围栏代码块不插换行点", () => {
    const { container } = render(<ChatMarkdown text={"```\na/b/c\n```"} />);
    expect(container.querySelectorAll("pre wbr").length).toBe(0);
  });
});

// Orca native-chat 默认不认单个 ~ 为删除线：中文回复里「11-02~11-06」「~/notes」常见，两个单 ~ 之间会被整段划掉。
describe("单个 ~ 不是删除线", () => {
  it("日期范围和 ~ 开头的路径照常显示，~~两个~~ 才划掉", async () => {
    const { render } = await import("@testing-library/react");
    const { ChatMarkdown } = await import("./ChatMarkdown");
    const { container } = render(<ChatMarkdown text={"第一周（11-02~11-06）没有周报，笔记在 ~/notes 里。~~作废~~"} />);
    const struck = [...container.querySelectorAll("del")].map((el) => el.textContent);
    expect(struck).toEqual(["作废"]);
    expect(container.textContent).toContain("11-02~11-06");
  });
});

// 流式中写了一半的标记：没闭合的 ** 会让后面整段变粗，半截链接露出语法，下一段到了又变回去。
describe("流式正文先补全半截标记", () => {
  it("没闭合的粗体、行内代码补上；半截链接只留文字；写完的正文原样", async () => {
    const { render } = await import("@testing-library/react");
    const { ChatMarkdown, healStreaming } = await import("./ChatMarkdown");
    expect(healStreaming("结论是 **加索引")).toBe("结论是 **加索引**");
    expect(healStreaming("跑 `bun run")).toBe("跑 `bun run`");
    const live = render(<ChatMarkdown text={"见 [文档](https://exam"} streaming />).container;
    expect(live.querySelector("a")).toBeNull();
    expect(live.textContent).toBe("见 文档");
    const bold = render(<ChatMarkdown text={"结论是 **加索引"} streaming />).container;
    expect(bold.querySelector("strong")?.textContent).toBe("加索引");
    const done = render(<ChatMarkdown text={"结论是 **加索引"} />).container;
    expect(done.querySelector("strong")).toBeNull();
  });
});
