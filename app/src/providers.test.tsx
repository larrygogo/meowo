import { describe, it, expect } from "vitest";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { renderToStaticMarkup } from "react-dom/server";
import { agentAssets, tintStyle } from "./providers";

// 这里**不再**守护「前端 key 集合 == Rust 枚举」：agent 名单由后端 list_agents() 下发，前端无从
// 也不必守护它。本文件改守真正属于前端的那部分——视觉资产的兜底行为。

describe("agent 视觉资产", () => {
  it("已知 agent 各有图标", () => {
    for (const id of ["claude", "kimi", "codex", "antigravity", "opencode"]) {
      expect(agentAssets(id).Icon, `缺少图标: ${id}`).toBeTruthy();
    }
  });

  it("每个 agent 的图标互不相同——漏登记会静默退化成中性兜底", () => {
    // 后端注册了 agent、前端忘了加资产，卡片不会报错，只会顶着一个灰方块出现（与「未知 agent」
    // 无从区分）。这条把它变成一次失败的断言。
    const ids = ["claude", "kimi", "codex", "antigravity", "opencode"];
    const icons = new Set(ids.map((id) => agentAssets(id).Icon));
    expect(icons.size, "有 agent 共用了同一个图标（多半是漏登记后落到了兜底）").toBe(ids.length);
    const fallback = agentAssets("__nope__").Icon;
    for (const id of ids) {
      expect(agentAssets(id).Icon, `${id} 落到了中性兜底`).not.toBe(fallback);
    }
  });

  it("目录里的每家都有真图标，不落到首字母方块", () => {
    // 设置 › Agent 列出目录里的全部 agent（可安装的也列）。2026-12-01 用户：「很多 logo 都还没有」。
    // 从后端目录源码读 id，新加一家忘了配图标时这里会失败。
    const src = readFileSync(join(__dirname, "../src-tauri/crates/meowo-agent/src/catalog.rs"), "utf8");
    const ids = [...new Set([...src.matchAll(/\bid: "([a-z0-9-]+)"/g)].map((m) => m[1]))];
    expect(ids.length).toBeGreaterThan(30);
    for (const id of ids) {
      const { Icon } = agentAssets(id);
      expect(renderToStaticMarkup(<Icon />), `${id} 没有图标，落到了首字母方块`).not.toContain("<text");
    }
  });

  it("没有图标的 agent 显示首字母方块", () => {
    const { Icon } = agentAssets("zz-new-agent");
    expect(renderToStaticMarkup(<Icon />)).toContain(">Z</text>");
  });

  it("未知 agent 走中性兜底，绝不伪装成 claude", () => {
    const unknown = agentAssets("__nope__");
    expect(unknown).toBeTruthy();
    // 关键回归：旧的 providerConfig 未知时回退 PROVIDERS.claude，于是一个本版本不认识的 agent
    // 会顶着 Claude 的赤陶徽标出现在卡片上。
    expect(unknown.Icon).not.toBe(agentAssets("claude").Icon);
    expect(unknown.needsTile).toBe(false);
    expect(unknown.tint).toBeUndefined();
  });

  it("只有 currentColor 徽标吃 tint；固定品牌色的不吃", () => {
    // claude 的 logomark 用 currentColor 绘制 → 由容器给品牌橙（主题明暗由 CSS 变量承担）。
    expect(tintStyle("claude")).toEqual({ color: "var(--cc-claude)" });
    // kimi(位图) / codex(自带黑底方块) / antigravity(自带彩色标) / opencode(自带黑底方块) 自带固定色，
    // 不设 color——否则会被容器染成 claude 的橙。
    for (const id of ["kimi", "codex", "antigravity", "opencode"]) {
      expect(tintStyle(id), `${id} 不该吃 tint`).toEqual({});
    }
    // 未知 agent 同样不染色。
    expect(tintStyle("__nope__")).toEqual({});
  });

  it("断开态不给 tint，让位给 .stk-agent-off 的灰", () => {
    // inline style 优先级高于 class：断开时若仍设 color，徽标不会转灰。
    expect(tintStyle("claude", false)).toEqual({});
    expect(tintStyle("claude", true)).toEqual({ color: "var(--cc-claude)" });
  });

  it("设置页所有徽标都不套方块底座（裸 logomark 呈现）", () => {
    // 现在五家在卡片头都是裸 logomark（claude 无底座、品牌色由容器给；codex/opencode/kimi
    // 自带方块/位图）。needsTile 全 false——那个 claude 橙底座（.provider-card-icon-tile）已不再启用。
    for (const id of ["claude", "kimi", "codex", "antigravity", "opencode"]) {
      expect(agentAssets(id).needsTile, `${id} 不该套方块底座`).toBe(false);
    }
  });
});
