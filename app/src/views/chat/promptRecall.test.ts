import { describe, expect, it } from "vitest";
import { promptRecallText } from "./promptRecall";

// ↑ 取回历史的召回规则（终端会话与对话会话共用）。期望值写死，不靠对照实现。
describe("promptRecallText", () => {
  it("普通消息原样召回", () => {
    expect(promptRecallText("把登录页修一下")).toBe("把登录页修一下");
  });

  it("纯图片消息退回文件名：Windows 反斜杠路径与正斜杠路径都只剩文件名", () => {
    expect(promptRecallText("[Image: source: C:\\Users\\me\\Pictures\\shot.png]")).toBe("shot.png");
    expect(promptRecallText("[Image: source: /tmp/a/b.png]")).toBe("b.png");
  });

  it("带图的消息只召回正文，路径不进输入框", () => {
    const text = promptRecallText("看看这张 [Image: source: C:\\tmp\\a.png]");
    expect(text).toContain("看看这张");
    expect(text).not.toContain("C:\\tmp");
  });

  it("空白消息召回空串", () => {
    expect(promptRecallText("   ")).toBe("");
  });
});
