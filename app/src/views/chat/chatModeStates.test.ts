import { describe, expect, it } from "vitest";
import { chatModeStates } from "./chatModeStates";

describe("对话界面会话底栏按存档显示（redteam-5 L7）", () => {
  it("刚切的档盖过会话记录里的旧模式", () => {
    expect(chatModeStates([{ dimension: "permission", value: "default" }], { permission: "acceptEdits", "meowo.ui": "chat" }, ["permission"]))
      .toEqual([{ dimension: "permission", value: "acceptEdits" }]);
  });
  it("不凭存档多出底栏没有的栏", () => {
    expect(chatModeStates([], { work: "default", model: "m", "meowo.ui": "chat" }, ["permission"])).toEqual([]);
  });
  it("计划开着时显示在权限栏；关了按权限档显示", () => {
    expect(chatModeStates([{ dimension: "permission", value: "default" }], { permission: "default", work: "plan" }, ["permission"], "permission"))
      .toEqual([{ dimension: "permission", value: "plan" }]);
    expect(chatModeStates([{ dimension: "permission", value: "plan" }], { permission: "acceptEdits", work: "default" }, ["permission"], "permission"))
      .toEqual([{ dimension: "permission", value: "acceptEdits" }]);
  });
  it("计划显示在权限栏的家：上报的 work 栏不再单独显示", () => {
    expect(chatModeStates([{ dimension: "permission", value: "default" }, { dimension: "work", value: "plan" }], { permission: "default", work: "plan" }, ["permission"], "permission"))
      .toEqual([{ dimension: "permission", value: "plan" }]);
  });
  it("计划关着时上报的 work 栏照常带值（不留一颗没值的钮）", () => {
    expect(chatModeStates([{ dimension: "approval", value: "auto" }, { dimension: "work", value: "default" }], {}, ["approval", "work"], "approval"))
      .toEqual([{ dimension: "approval", value: "auto" }, { dimension: "work", value: "default" }]);
  });
});
