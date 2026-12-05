import { describe, expect, it } from "vitest";
import { replyPreviewText } from "./replyPreview";

describe("replyPreviewText", () => {
  it("没有正文或清完为空时返回 null（调用方整行不渲染）", () => {
    expect(replyPreviewText(null)).toBeNull();
    expect(replyPreviewText(undefined)).toBeNull();
    expect(replyPreviewText("")).toBeNull();
    expect(replyPreviewText("  \n\t ")).toBeNull();
    expect(replyPreviewText("```\n```")).toBeNull();
    expect(replyPreviewText("---")).toBeNull();
  });

  it("换行处补逗号，行内连续空白压成单个空格", () => {
    expect(replyPreviewText("第一行\n\n  第二行\t第三段")).toBe("第一行，第二行 第三段");
  });

  it("去掉行内强调、代码、删除线记号，保留文字", () => {
    expect(replyPreviewText("改完了，**12 个测试全部通过**。规则在 `src/schemas/login.ts`，~~旧写法~~ *已删*。"))
      .toBe("改完了，12 个测试全部通过。规则在 src/schemas/login.ts，旧写法 已删。");
  });

  it("去掉标题、引用、列表、任务框记号", () => {
    expect(replyPreviewText("## 结论\n> 注意\n- 第一条\n* 第二条\n1. 第三条\n- [x] 已完成"))
      .toBe("结论：注意，第一条，第二条，第三条，已完成");
  });

  it("链接只留文字、图片只留替代文字、代码围栏行去掉", () => {
    expect(replyPreviewText("```bash\nnpm ci\n```\n详见 [构建日志](https://ci.example/run/42) ![截图](a.png)"))
      .toBe("npm ci，详见 构建日志 截图");
  });

  it("snake_case 标识符里的下划线不当强调吃掉", () => {
    expect(replyPreviewText("在 payment_callback 和 order_id 上加了唯一约束")).toBe("在 payment_callback 和 order_id 上加了唯一约束");
    expect(replyPreviewText("这是 _重点_ 内容")).toBe("这是 重点 内容");
  });

  it("纯文字原样返回", () => {
    expect(replyPreviewText("Done.")).toBe("Done.");
  });

  it("换行处没有标点时补断句：标题补冒号，中文补逗号，已有句号的直接接", () => {
    expect(replyPreviewText("## 结论\n重复扣款来自回调重试。\n已加唯一约束")).toBe("结论：重复扣款来自回调重试。已加唯一约束");
    expect(replyPreviewText("## Summary\nAll tests pass\nready to merge")).toBe("Summary: All tests pass, ready to merge");
  });
});
