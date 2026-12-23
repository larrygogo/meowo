import { describe, expect, it } from "vitest";
import { zh } from "../../i18n/zh";
import { chatFailureText } from "./chatFailure";

describe("对话界面失败文案", () => {
  const t = zh as never;
  it("未登录、服务商拒绝写人话，后接原话的最后一行", () => {
    expect(chatFailureText({ kind: "auth", message: "x", detail: "trace\nError: 401 Unauthorized" }, "Codex", t))
      .toBe("Codex 没登录或登录已失效：Error: 401 Unauthorized");
    expect(chatFailureText({ kind: "provider", message: "x", detail: "invalid API key" }, "OpenCode", t))
      .toBe("OpenCode 没接受这条消息：invalid API key");
  });
  it("子任务写入被拦截时用本地语言说明原因", () => {
    expect(chatFailureText({ kind: "other", message: "delegation/readonly" }, "Codex", t)).toContain("只读");
  });
  it("模型没切成时说明消息没有发出，并带上原话", () => {
    const failure = { kind: "other", message: "settings/model_not_applied：model not found", detail: "model not found" };
    expect(chatFailureText(failure, "Kimi", t)).toBe("模型没有切换成功，消息没有发出。请重试或换一个模型：model not found");
    expect(chatFailureText({ ...failure, kind: "auth", detail: "401 Unauthorized" }, "Kimi", t)).toContain("没登录");
  });
  it("其余照后端的一句话，原话已在句中不重复", () => {
    expect(chatFailureText({ kind: "other", message: "握手超时" }, "Kimi", t)).toBe("握手超时");
    expect(chatFailureText({ kind: "other", message: "进程退出：boom", detail: "boom" }, "Kimi", t)).toBe("进程退出：boom");
  });
});
