import { describe, expect, it } from "vitest";
import { CHAT_SLASH_LIMITS, chatHostCommand, chatSlashMatches, chatSlashRows, matchEffort, type ChatSlashOptions } from "./chatSlashCommands";

const text = {
  model: "换模型",
  effort: "换思考档",
  modes: { plan: "切到计划", default: "切回默认" },
  clear: "清空上下文",
  compact: "压缩上下文",
  fork: "分叉",
  resume: "找会话",
  usage: "用量",
};
const bare: ChatSlashOptions = { modes: [], fork: false, usage: false, compact: true, effort: true, text };
const codex: ChatSlashOptions = {
  modes: [
    { name: "plan", option: "collaboration", choice: "plan" },
    { name: "default", option: "collaboration", choice: "default" },
  ],
  fork: true,
  compact: true,
  effort: true,
  usage: true,
  text,
};

describe("chatSlashRows", () => {
  it("没有可用档位或压缩入口时不展示对应的宿主命令", () => {
    const unavailable = { ...bare, effort: false, compact: false };
    expect(chatSlashRows([], unavailable).map((row) => row.name)).toEqual(["/model", "/clear", "/resume"]);
    const rows = chatSlashRows([
      { name: "effort", kind: "command", token: "/" },
      { name: "compact", kind: "command", token: "/" },
    ], unavailable);
    expect(rows.filter((row) => !row.host).map((row) => row.name)).toEqual(["/effort", "/compact"]);
    expect(chatHostCommand("/effort high", rows)).toBeNull();
  });

  it("宿主有思考档和压缩入口时两条都显示", () => {
    expect(chatSlashRows([], bare).map((row) => row.name))
      .toEqual(["/model", "/effort", "/clear", "/compact", "/resume"]);
  });

  it("切模式、分叉、用量按声明和能力列出", () => {
    expect(chatSlashRows([], codex).map((row) => row.name))
      .toEqual(["/model", "/effort", "/plan", "/default", "/clear", "/compact", "/fork", "/resume", "/usage"]);
    expect(chatSlashRows([], codex).find((row) => row.name === "/default")?.mode)
      .toEqual({ option: "collaboration", choice: "default" });
  });

  it("宿主命令在前，Agent 的命令其次、技能最后；同名命令以宿主为准", () => {
    const rows = chatSlashRows([
      { name: "docs", kind: "skill", token: "/", description: "Write docs" },
      { name: "compact", kind: "command", token: "/", description: "agent compact" },
      { name: "review", kind: "command", token: "/", argumentHint: "[pr]" },
      { name: "pdf", kind: "skill", token: "$" },
    ], bare);
    expect(rows.map((row) => row.name)).toEqual(["/model", "/effort", "/clear", "/compact", "/resume", "/review", "/docs", "$pdf"]);
    expect(rows.find((row) => row.name === "/compact")?.description).toBe("压缩上下文");
    expect(rows.find((row) => row.name === "/review")?.argumentHint).toBe("[pr]");
  });

  it("Kimi 报成命令的 skill:xxx 归到技能组", () => {
    const rows = chatSlashRows([
      { name: "skill:pdf", kind: "command", token: "/" },
      { name: "init", kind: "command", token: "/" },
    ], bare);
    expect(rows.find((row) => row.name === "/skill:pdf")?.kind).toBe("skill");
    expect(rows.slice(-2).map((row) => row.name)).toEqual(["/init", "/skill:pdf"]);
  });

  it("Agent 还没报目录时用命令文件垫底，只取用户级、项目级", () => {
    const rows = chatSlashRows(undefined, {
      ...bare,
      fallback: [
        { name: "/help", description: null, source: "builtin" },
        { name: "/deploy", description: "Ship it", source: "project" },
        { name: "/mine", description: null, source: "user" },
      ],
    });
    expect(rows.map((row) => row.name)).toEqual(["/model", "/effort", "/clear", "/compact", "/resume", "/deploy", "/mine"]);
  });

  it("报了目录（哪怕是空的）就不垫底", () => {
    const rows = chatSlashRows([], { ...bare, fallback: [{ name: "/deploy", description: null, source: "project" }] });
    expect(rows.some((row) => row.name === "/deploy")).toBe(false);
  });
});

describe("chatSlashMatches", () => {
  const rows = chatSlashRows([
    { name: "review", kind: "command", token: "/", description: "Review a pull request" },
    { name: "docs", kind: "skill", token: "/", description: "Write docs" },
    { name: "pdf", kind: "skill", token: "$", description: "Read PDFs" },
  ], bare);

  it("名字前缀优先，其次按名字或说明包含", () => {
    expect(chatSlashMatches(rows, "/", "re").map((row) => row.name)).toEqual(["/resume", "/review"]);
    expect(chatSlashMatches(rows, "/", "pull").map((row) => row.name)).toEqual(["/review"]);
  });

  it("按前缀分开：$ 只列 $ 开头的", () => {
    expect(chatSlashMatches(rows, "$", "").map((row) => row.name)).toEqual(["$pdf"]);
  });

  it("命令、技能各自限条数", () => {
    const many = chatSlashRows(
      Array.from({ length: 80 }, (_, i) => ({ name: `c${i}`, kind: "command" as const, token: "/" })),
      bare,
    );
    expect(chatSlashMatches(many, "/", "").filter((row) => row.kind === "command")).toHaveLength(CHAT_SLASH_LIMITS.command);
  });
});

describe("chatHostCommand", () => {
  const rows = chatSlashRows(undefined, codex);
  it("认出宿主命令和参数", () => {
    expect(chatHostCommand("/model sonnet", rows)).toEqual({ command: "model", name: "/model", args: "sonnet" });
    expect(chatHostCommand("  /PLAN ", rows))
      .toEqual({ command: "mode", name: "/plan", args: "", mode: { option: "collaboration", choice: "plan" } });
    expect(chatHostCommand("/compact keep the API notes", rows)).toEqual({ command: "compact", name: "/compact", args: "keep the API notes" });
  });
  it("别的命令和普通消息不算", () => {
    expect(chatHostCommand("/review", rows)).toBeNull();
    expect(chatHostCommand("please /clear", rows)).toBeNull();
    expect(chatHostCommand("/plan", chatSlashRows(undefined, bare))).toBeNull();
    expect(chatHostCommand("/fork", chatSlashRows(undefined, bare))).toBeNull();
  });
});

describe("matchEffort", () => {
  it("不分大小写匹配档位", () => {
    expect(matchEffort(["low", "medium", "high"], "HIGH")).toBe("high");
    expect(matchEffort(["low", "medium", "high"], "max")).toBeNull();
  });
});
