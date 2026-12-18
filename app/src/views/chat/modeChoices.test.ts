import { describe, expect, it } from "vitest";
import { zh } from "../../i18n/zh";
import { en } from "../../i18n/en";
import { descriptors } from "../../test/agents";
import { PERMISSION_TIER_OF } from "../../i18n/permissionTiers";
import { initialChoice, launchChoiceName, launchChoiceSub, modeChoiceViews, modelChoiceRows, planToggle, screenShowsAny, traitsSummary, withModelCatalog } from "./modeChoices";

const optionOf = (provider: string, id: string) => {
  const option = descriptors([provider]).find((agent) => agent.id === provider)?.launch_options.find((candidate) => candidate.id === id);
  if (!option) throw new Error(`${provider}.${id} 未声明`);
  return option;
};

describe("模式统一说法", () => {
  it("Kimi yolo 是「替我批准」，Kimi auto 和 Codex yolo 才是「完全访问」：同名档不同叫法", () => {
    const kimi = modeChoiceViews(zh, optionOf("kimi", "permission"));
    const codex = modeChoiceViews(zh, optionOf("codex", "approval"));
    // 主文字和第二行都按权限档统一取（2026-12-01），CLI 原名只在小字。
    expect(kimi.find((view) => view.value === "yolo")).toMatchObject({ label: "替我批准", desc: undefined });
    expect(codex.find((view) => view.value === "yolo")).toMatchObject({ label: "完全访问", desc: undefined });
    // 小字是 CLI 原名，说明来自各家原文提炼。
    expect(kimi.find((view) => view.value === "yolo")?.detail).toBe("Ask When Needed");
    expect(kimi.find((view) => view.value === "auto")?.label).toBe("完全访问");
  });

  it("胶囊短名说中文统一说法，CLI 原名只在小字；计划维度说开没开", () => {
    const codex = modeChoiceViews(zh, optionOf("codex", "approval"));
    expect(codex.find((view) => view.value === "ask")).toMatchObject({ short: "请求批准", detail: "Ask for approval" });
    expect(codex.find((view) => view.value === "approveForMe")?.short).toBe("替我批准");
    expect(planToggle(optionOf("kimi", "work"))).toEqual({ on: "plan", off: "default" });
    expect(planToggle(optionOf("codex", "collaboration"))).toEqual({ on: "plan", off: "default" });
    // OpenCode 的 build / plan 各有自己的权限，不是开关；Antigravity 的 plan 是 --mode 三档之一。
    expect(planToggle(optionOf("opencode", "agent"))).toBeNull();
    expect(planToggle(optionOf("antigravity", "approval"))).toBeNull();
    expect(modeChoiceViews(zh, optionOf("kimi", "work")).map((view) => view.short)).toEqual(["计划：关", "计划：开"]);
  });

  /// 截图复核：Codex「Ask for approval」与「Approve for me」主文字曾都是「常规自动做，危险的才问」，分不清。
  /// 同一家同一栏各档的短名必须互不重复；第二行说明 ≤20 字，菜单里不折出单字行。
  it("同一家各档短名唯一，说明不超过 20 字", () => {
    for (const agent of descriptors(["claude", "codex", "kimi", "antigravity", "opencode"])) {
      for (const option of agent.launch_options) {
        const views = modeChoiceViews(zh, option, null, [{ option: option.id, id: "reviewer", label: "reviewer" }]);
        const shorts = views.map((view) => view.short);
        expect(new Set(shorts).size, `${agent.id}.${option.id}: ${shorts.join(" / ")}`).toBe(shorts.length);
        for (const view of views) {
          if (option.choices.some((choice) => choice.traits)) expect(view.label).toBe(view.short);
          expect([...(view.desc ?? "")].length, `${agent.id}.${option.id}.${view.value}: ${view.desc}`).toBeLessThanOrEqual(20);
        }
      }
    }
  });

  /// 权限档统一（2026-12-01 用户：「这个权限的文案还是不统一」「参考 orca 的，同时不要有下面的解释」）：
  /// 各家归到同一档的名字一样，菜单里不带说明；设置页、新建页与对话页取同一份名字。
  it("权限档跨家同名、不带说明，设置页与对话页同源", () => {
    for (const dict of [zh, en]) {
      const byTier = new Map<string, Set<string>>();
      for (const agent of descriptors(["claude", "codex", "kimi", "antigravity", "opencode"])) {
        for (const option of agent.launch_options) {
          const views = modeChoiceViews(dict, option);
          for (const choice of option.choices) {
            const tier = choice.desc ? PERMISSION_TIER_OF[choice.desc] : undefined;
            if (!tier) continue;
            const view = views.find((candidate) => candidate.value === choice.id)!;
            expect(view.short, `${agent.id}.${choice.id}`).toBe(dict.newSession.permissionTier[tier]);
            expect(view.desc, `${agent.id}.${choice.id}`).toBeUndefined();
            expect(launchChoiceName(dict, option, choice)).toBe(view.short);
            expect(launchChoiceSub(dict, option, choice)).toBeUndefined();
            byTier.set(tier, new Set([...(byTier.get(tier) ?? []), view.short]));
          }
        }
      }
      for (const [tier, names] of byTier) expect([...names], tier).toHaveLength(1);
    }
    // 每家权限栏的每一档都归了档，没有漏成英文原名的（Kimi Always Ask 曾漏）。
    for (const agent of descriptors(["claude", "codex", "kimi", "antigravity"])) {
      for (const option of agent.launch_options.filter((candidate) => candidate.id === "permission" || candidate.id === "approval")) {
        for (const choice of option.choices) expect(choice.desc && PERMISSION_TIER_OF[choice.desc], `${agent.id}.${choice.id}`).toBeTruthy();
      }
    }
    // Claude 的档位与顺序固定；Kimi 的 auto 是完全访问，Claude 的 auto 是替我批准，不混。
    expect(modeChoiceViews(zh, optionOf("claude", "permission")).map((view) => view.short))
      .toEqual(["请求批准", "接受编辑", "替我批准", "完全访问", "使用 Claude 自己的设置"]);
    // 计划模式不在权限里，单独一栏（2026-12-01 用户：「计划模式和上面的权限根本不冲突，而且也不互斥」）。
    expect(modeChoiceViews(zh, optionOf("claude", "work")).map((view) => view.short)).toEqual(["计划：关", "计划：开"]);
    expect(modeChoiceViews(zh, optionOf("antigravity", "work")).map((view) => view.short)).toEqual(["计划：关", "计划：开"]);
    expect(modeChoiceViews(zh, optionOf("kimi", "permission")).map((view) => view.short)).toEqual(["请求批准", "替我批准", "完全访问"]);
    const kimiPlan = modeChoiceViews(zh, optionOf("kimi", "work")).find((view) => view.value === "plan");
    expect(kimiPlan).toMatchObject({ short: "计划：开", desc: zh.modes.desc["kimi.work.plan"] });
  });

  /// 做空 M1：Kimi 没有改回「每步都问」的参数；CLI 配置默认是别的档时这一档选不到，说明原因。
  it("配置默认档不是它时，无参数的明确档选不到", () => {
    const kimi = modeChoiceViews(zh, optionOf("kimi", "permission"), { model: null, choices: { permission: "yolo" } });
    expect(kimi.find((view) => view.value === "manual")).toMatchObject({ disabled: true, desc: zh.modes.configLocked("替我批准") });
    expect(kimi.find((view) => view.value === "yolo")?.disabled).toBeUndefined();
    expect(modeChoiceViews(zh, optionOf("kimi", "permission"), { model: null, choices: { permission: "manual" } }).some((view) => view.disabled)).toBe(false);
    // Antigravity 三档都显式带 --mode，配置默认是什么都选得到。
    expect(modeChoiceViews(zh, optionOf("antigravity", "approval"), { model: null, choices: { approval: "plan" } }).some((view) => view.disabled)).toBe(false);
  });

  it("只规划的档把「只出方案」放在最前", () => {
    // 说明里一律中文逗号分隔（第三轮 C8）。
    expect(traitsSummary(zh, { edits: "blocked", commands: "inherit", plan_only: true })).toBe("只出计划，不改文件，执行命令时按权限档询问");
  });

  it("没有统一说法的「默认」档按 CLI 配置说：读得到配置就说成那一档", () => {
    const codex = optionOf("codex", "approval");
    const unknown = modeChoiceViews(zh, codex).find((view) => view.value === "default");
    expect(unknown).toMatchObject({ label: "使用 Codex 自己的设置", desc: undefined });
    // 新建页读得到配置：不列「默认（只读）」与「只读」两行，只留「只读」并标「默认」（第三轮 C7）。
    const resolved = modeChoiceViews(zh, codex, { model: null, choices: { approval: "readOnly" } });
    expect(resolved.some((view) => view.value === "default")).toBe(false);
    expect(resolved.find((view) => view.value === "readOnly")).toMatchObject({ label: "只读", tag: zh.modes.defaultTag });
    expect(resolved.filter((view) => view.tag)).toHaveLength(1);
  });

  /// Codex「请求批准」与「替我批准」三维相同，归到不同的档，说明也分得开。
  it("三维相同的档按权限档区分说明；非权限栏仍用各自的说明", () => {
    const codex = modeChoiceViews(zh, optionOf("codex", "approval"));
    const ask = codex.find((view) => view.value === "ask")?.desc;
    const review = codex.find((view) => view.value === "approveForMe")?.desc;
    expect(ask).toBeUndefined();
    expect(review).toBeUndefined();
    expect(codex.find((view) => view.value === "ask")?.short).not.toBe(codex.find((view) => view.value === "approveForMe")?.short);
    expect(modeChoiceViews(zh, optionOf("kimi", "work")).find((view) => view.value === "default")?.desc).toBe("按权限档执行");
    expect(modeChoiceViews(zh, optionOf("codex", "collaboration")).find((view) => view.value === "default")?.desc).toBe("按权限档执行");
    // 中英成对：每个说明键英文也有。
    for (const key of Object.keys(zh.modes.desc)) expect(en.modes.desc[key], key).toBeTruthy();
  });

  /// 第三轮 C3/C7：桌面与手机新建页同一份模型行。配置写明的、或清单标 is_default 的默认模型只留一行
  /// （值为空串 = 不传 -m）并标「默认」；读不到才留「默认（按 CLI 配置）」。
  it("新建页模型清单：默认模型只留一行并标默认", () => {
    const catalog = [
      { id: "k3", label: "K3", group: null, uncertain: false, relay: false, is_default: false },
      { id: "k31", label: "K3.1 Pro", group: null, uncertain: false, relay: false, is_default: true },
    ] as never[];
    const byFlag = modelChoiceRows(zh, catalog, null);
    expect(byFlag.map((row) => [row.value, row.label, row.tag ?? null])).toEqual([["k3", "K3", null], ["", "K3.1 Pro", "默认"]]);
    const byConfig = modelChoiceRows(zh, catalog, { model: "k3", choices: {} });
    expect(byConfig.map((row) => [row.value, row.tag ?? null])).toEqual([["", "默认"], ["k31", null]]);
    const unknown = modelChoiceRows(zh, catalog.map((entry: { is_default: boolean }) => ({ ...entry, is_default: false })) as never[], null);
    expect(unknown[0]).toMatchObject({ value: "", label: zh.modes.followConfig(zh.modes.followConfigUnknown) });
  });

  /// 第四轮 M1：配置里的模型不在清单里时单独一行标默认（不传 -m）；清单自带的默认模型不标、可以带 -m 单独选。
  it("新建页模型清单：配置模型不在清单里时单列一行", () => {
    const catalog = [
      { id: "gpt-5.6", label: "GPT-5.6", group: null, uncertain: false, relay: false, is_default: true },
      { id: "gpt-5.6-mini", label: "GPT-5.6 Mini", group: null, uncertain: false, relay: false, is_default: false },
    ] as never[];
    const rows = modelChoiceRows(zh, catalog, { model: "my-proxy-model", choices: {} });
    expect(rows.map((row) => [row.value, row.label, row.tag ?? null])).toEqual([
      ["", "my-proxy-model", "默认"],
      ["gpt-5.6", "GPT-5.6", null],
      ["gpt-5.6-mini", "GPT-5.6 Mini", null],
    ]);
    expect(rows.filter((row) => row.tag).length).toBe(1);
  });

  it("OpenCode 自定义 agent 附在末尾，没有统一说法", () => {
    const views = modeChoiceViews(zh, optionOf("opencode", "agent"), null, [{ option: "agent", id: "reviewer", label: "reviewer" }]);
    expect(views.map((view) => view.value)).toEqual(["build", "plan", "reviewer"]);
    expect(views[2].desc).toBe(zh.modes.customAgent);
  });

  it("新建页预选：明确选过的非默认档 > CLI 配置默认 > 插件 default", () => {
    const agy = optionOf("antigravity", "approval");
    expect(initialChoice(agy, undefined, { model: null, choices: { approval: "accept-edits" } })).toBe("accept-edits");
    expect(initialChoice(agy, "auto", { model: null, choices: { approval: "accept-edits" } })).toBe("accept-edits");
    const claude = optionOf("claude", "permission");
    expect(initialChoice(claude, "acceptEdits", { model: null, choices: { permission: "default" } })).toBe("acceptEdits");
    expect(initialChoice(agy, undefined, null)).toBe("auto");

  });

  it("新建页模型栏：清单读回来后存的型号不在里面才作废，没读回来照旧用存的", () => {
    const model = optionOf("claude", "model");
    const entry = (id: string, relay: boolean) => ({ id, label: id, group: null, efforts: [], default_effort: null, is_default: false, uncertain: false, relay });
    // 登录账号：清单还在读，上次选的具体型号照旧带上。
    expect(initialChoice(model, "claude-opus-4-8", null, false)).toBe("claude-opus-4-8");
    // 换成 API 账号：中转站清单里没有上次的型号，回到默认。
    const relayed = withModelCatalog(model, [entry("relay-only-model-x", true)], "claude-opus-4-8");
    expect(initialChoice(relayed, "claude-opus-4-8", null, true)).toBe(model.default);
    expect(initialChoice(relayed, "relay-only-model-x", null, true)).toBe("relay-only-model-x");
    // 中转站清单不补内置组合别名。
    const kept = withModelCatalog(model, [entry("relay-only-model-x", true)], "opusplan");
    expect(kept.choices.map((choice) => choice.id)).not.toContain("opusplan");
  });

  /// Kimi 2.6 首条消息前的屏幕原文（research-kimi-gemini §2.6 e4 Q1）；窄终端会折行。
  it("认出等第一条消息的原文，折行也认", () => {
    const marker = "No session yet — one will be created on your first message.";
    expect(screenShowsAny(["  Session:", "  No session yet — one will be created on your first message."], [marker])).toBe(true);
    expect(screenShowsAny(["  No session yet — one will be created", "  on your first message."], [marker])).toBe(true);
    expect(screenShowsAny(["  Session: session_abc"], [marker])).toBe(false);
    // 行首锚定：对话正文里引用这句不算（做空 L1）。
    expect(screenShowsAny(["  › 屏幕上写着 No session yet — one will be created on your first message."], [marker])).toBe(false);
  });
});

describe("静态模型栏按 CLI 清单展开", () => {
  const entry = (id: string, label: string) => ({ id, label, group: null, efforts: [], default_effort: null, is_default: false, uncertain: false, relay: false });
  const catalog = [entry("opus", "Opus 5.5"), entry("fable", "Fable 5.2"), entry("claude-opus-4-8", "Opus 4.8")];

  it("默认档在前，其后照 CLI 顺序和名字，不再列写死的别名", () => {
    const model = withModelCatalog(optionOf("claude", "model"), catalog);
    expect(model.choices.map((choice) => [choice.id, choice.label])).toEqual([
      ["default", "Default"], ["opus", "Opus 5.5"], ["fable", "Fable 5.2"], ["claude-opus-4-8", "Opus 4.8"],
    ]);
    expect(model.choices.find((choice) => choice.id === "claude-opus-4-8")?.args).toEqual(["--model", "claude-opus-4-8"]);
  });

  it("清单里没有的旧档只在正选着时补在末尾；清单为空或不是模型栏时原样返回", () => {
    const option = optionOf("claude", "model");
    expect(withModelCatalog(option, catalog, "opusplan").choices.at(-1)?.id).toBe("opusplan");
    expect(withModelCatalog(option, catalog).choices.some((choice) => choice.id === "opusplan")).toBe(false);
    expect(withModelCatalog(option, catalog, "opus").choices.filter((choice) => choice.id === "opus")).toHaveLength(1);
    expect(withModelCatalog(option, [])).toBe(option);
    const permission = optionOf("claude", "permission");
    expect(withModelCatalog(permission, catalog)).toBe(permission);
  });
});
