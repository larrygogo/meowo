import { describe, it, expect, beforeEach } from "vitest";
import { applyLearnedLabels, currentPresetId, loadLearnedLabels, modelDisplayLabel, saveLearnedLabels } from "./modelLabels";

const presets = [
  { id: "fable", label: "Fable" },
  { id: "opus", label: "Opus" },
  { id: "sonnet", label: "Sonnet" },
  { id: "haiku", label: "Haiku" },
  { id: "opusplan", label: "Opus Plan" },
];

describe("模型标签学习", () => {
  beforeEach(() => localStorage.clear());

  /// 核心诉求：清单标签由 CLI 现给，宿主那份只是兜底——CLI 改版（Opus → Opus 5）不必改代码。
  it("用 CLI 菜单的真实标签替换内置标签", () => {
    const applied = applyLearnedLabels(presets, ["Fable 5", "Opus 5", "Sonnet 5", "Haiku 4.5"]);
    expect(applied.map((p) => p.label)).toEqual(["Fable 5", "Opus 5", "Sonnet 5", "Haiku 4.5", "Opus Plan"]);
    // 别名不动：切换仍走 `/model <别名>`，那是 CLI 文档化的稳定契约。
    expect(applied.map((p) => p.id)).toEqual(presets.map((p) => p.id));
  });

  /// "Opus Plan" 同时含 opus 与 opusplan（规范化后），必须落到更长的 opusplan 上，
  /// 否则 opus 会被写成 "Opus Plan"，用户点「Opus」实际切到了 opusplan。
  it("多别名命中时取最长匹配", () => {
    const applied = applyLearnedLabels(presets, ["Opus Plan", "Opus 5"]);
    expect(applied.find((p) => p.id === "opusplan")?.label).toBe("Opus Plan");
    expect(applied.find((p) => p.id === "opus")?.label).toBe("Opus 5");
  });

  it("学不到的预设保留内置标签，菜单里的陌生条目被忽略", () => {
    const applied = applyLearnedLabels(presets, ["Opus 5", "Some New Model"]);
    expect(applied.find((p) => p.id === "opus")?.label).toBe("Opus 5");
    expect(applied.find((p) => p.id === "sonnet")?.label).toBe("Sonnet");
    expect(applied).toHaveLength(presets.length);
  });

  it("没学过时原样返回", () => {
    expect(applyLearnedLabels(presets, null)).toEqual(presets);
    expect(applyLearnedLabels(presets, [])).toEqual(presets);
  });

  /// 缓存按 provider + CLI 版本：CLI 升级后旧标签自动失效、重新学一次。
  it("缓存按 CLI 版本隔离，升级后旧条目被清掉", () => {
    saveLearnedLabels("claude", "2.1.0", ["Opus 5"]);
    expect(loadLearnedLabels("claude", "2.1.0")).toEqual(["Opus 5"]);
    expect(loadLearnedLabels("claude", "2.2.0")).toBeNull();

    saveLearnedLabels("claude", "2.2.0", ["Opus 6"]);
    expect(loadLearnedLabels("claude", "2.2.0")).toEqual(["Opus 6"]);
    // 同 provider 的旧版本条目不再有意义，顺手清掉，别让存储无限长。
    expect(loadLearnedLabels("claude", "2.1.0")).toBeNull();
  });

  it("不同 provider 互不干扰", () => {
    saveLearnedLabels("claude", "2.1.0", ["Opus 5"]);
    saveLearnedLabels("kimi", "1.0.0", ["K2"]);
    expect(loadLearnedLabels("claude", "2.1.0")).toEqual(["Opus 5"]);
    expect(loadLearnedLabels("kimi", "1.0.0")).toEqual(["K2"]);
  });
});

describe("currentPresetId", () => {
  const presets = [
    { id: "opus", label: "Opus 5" },
    { id: "opusplan", label: "Opus Plan" },
    { id: "sonnet", label: "Sonnet 5" },
  ];
  /// 状态行报 "Opus 5.5"、菜单写 "Opus 5"（实拍）：整串比对一个都勾不上，按别名取最长匹配。
  it("全名对不上时按别名最长匹配", () => {
    expect(currentPresetId(presets, "Opus 5.5")).toBe("opus");
    expect(currentPresetId(presets, "Opus Plan")).toBe("opusplan");
    expect(currentPresetId(presets, "sonnet")).toBe("sonnet");
    expect(currentPresetId(presets, "Haiku 4.5")).toBeNull();
    expect(currentPresetId(presets, null)).toBeNull();
  });
  /// 1M 档（opus[1m]）的状态行名字和普通档一样（"Opus 5.5"），只能靠上下文窗口区分：
  /// 改前勾永远落在普通档上，用户切到 1M 后菜单看着像没切过去（2026-11-12 leader 报「切模型无法生效」）。
  it("上下文窗口是 100 万时勾在 [1m] 档，否则勾普通档", () => {
    const withLong = [...presets, { id: "opus[1m]", label: "Opus 5 (1M)" }];
    expect(currentPresetId(withLong, "Opus 5.5", 1_000_000)).toBe("opus[1m]");
    expect(currentPresetId(withLong, "Opus 5.5", 200_000)).toBe("opus");
    expect(currentPresetId(withLong, "Opus 5.5")).toBe("opus");
    // 没有对应的 1M 档时照旧
    expect(currentPresetId(withLong, "Sonnet 5", 1_000_000)).toBe("sonnet");
  });
});

describe("modelDisplayLabel", () => {
  it.each([
    ["gpt-6.3-astra", "GPT-6.3-Astra"],
    ["gemini-helium-high", "Gemini Helium (High)"],
    ["claude-opus-5-5", "Claude Opus 5.5"],
    ["claude-fable-5-1[1m]", "Claude Fable 5.1 (1M)"],
    ["auto[1m]", "Auto (1M)"],
    ["anthropic/claude-3-5-sonnet", "Claude 3.5 Sonnet"],
    ["kimi-code/k3", "K3"],
  ])("把历史模型 ID %s 格式化为 %s", (id, expected) => {
    expect(modelDisplayLabel(id)).toBe(expected);
  });

  it("目录有正式标签时优先保留正式标签", () => {
    expect(modelDisplayLabel("gemini-helium-high", "Gemini Helium (High)")).toBe("Gemini Helium (High)");
  });

  it("历史已经保存正式名称时不重新改写大小写", () => {
    expect(modelDisplayLabel("Claude Opus 5.5")).toBe("Claude Opus 5.5");
  });
});
