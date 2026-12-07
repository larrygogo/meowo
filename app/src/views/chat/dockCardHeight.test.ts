import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

// dock 里的卡（Lead 关卡）按 --chat-overlay-room 限高会自激闪烁：room = 消息区高度，dock 卡越高
// 消息区越矮。2026-11-11 leader 录屏，最小复现卡高 104↔483px 来回跳（scratchpad flicker/repro）。
const read = (p: string) => readFileSync(resolve(__dirname, p), "utf8");
// 选择器按行首（可带缩进）匹配：只按子串找，「.x > .dock-work-body {」这类复合选择器会被当成「.dock-work-body {」。
const rule = (css: string, selector: string) => {
  const lines = css.split("\n");
  const index = lines.findIndex((line) => line.trimStart().startsWith(`${selector} {`));
  if (index < 0) return "";
  const at = lines.slice(0, index).reduce((sum, line) => sum + line.length + 1, 0);
  return css.slice(at, css.indexOf("}", at));
};

// 停靠面板（Lead/计划/进度/后台任务/子代理）曾挂在 dock 上沿、只按 min(300px, 50vh) 限高：dock 里有
// 关卡卡片时面板整块盖住标题栏并伸出窗口顶（做空实测 1200×760：.panel-lead 在 y=-94..96）。
describe("停靠面板不越过标题栏", () => {
  const css = read("../../styles.css");
  const body = rule(css, ".dock-work-panel");
  it("面板贴着胶囊行上方的锚点向上弹，不再挂 dock 上沿", () => {
    expect(body).toContain("bottom: 0");
    expect(body).not.toContain("bottom: 100%");
    expect(rule(css, ".chat-dock > .dock-work-anchor")).toContain("height: 0");
  });
  it("限高读 --dock-panel-room（锚点到标题栏下沿），超出面板内滚动", () => {
    expect(body).toMatch(/max-height:[^;]*--dock-panel-room/);
    expect(body).toContain("overflow: hidden");
    expect(rule(css, ".dock-work-body")).toContain("overflow-y: auto");
  });
  it("桌面四种面板由同一个锚点渲染；手机 Lead 改走全屏 portal", () => {
    const src = read("./DockWork.tsx");
    expect(src).toContain('<div className="dock-work-anchor" ref={anchorRef}>{leadPhoneOpen ? null : openPanel}</div>');
    expect(src).toContain('<BottomSheet className="lead-sheet"');
    expect(src).toContain("document.body");
    // 面板不许再作为 dock 的直接子节点渲染（那样又回到挂 dock 上沿）。
    expect(src.match(/^ {6}\{panel === /gm)).toBeNull();
  });
});

// 待拍板卡收进了 Lead 面板（用户 2026-12-05）：对话底部不再常驻，面板放卡时放宽高度，仍钳在锚点到标题栏之间。
describe("待拍板卡在 Lead 面板里", () => {
  const css = read("../../styles.css");
  it("放卡时面板放宽限高，仍读 --dock-panel-room 不越过标题栏", () => {
    const body = rule(css, ".dock-work-panel.panel-lead:has(.lead-gate-card)");
    expect(body).toMatch(/max-height:[^;]*--dock-panel-room/);
  });
  it("对话底部不再常驻卡片：DockWork 只把卡片交给 Lead 面板", () => {
    const src = read("./DockWork.tsx");
    expect(src).toContain("gate={gateCard}");
    expect(src.match(/<LeadGateCard/g)).toHaveLength(1);
  });
});

describe("dock 里的卡不按浮层剩余高度限高", () => {
  it("桌面：.chat-dock > .chat-approval 有固定上限，且不读 --chat-overlay-room", () => {
    const body = rule(read("../../styles.css"), ".chat-dock > .chat-approval");
    expect(body).toContain("max-height");
    expect(body).not.toContain("--chat-overlay-room");
  });
  it("手机：body.remote-ui 下同样覆盖", () => {
    const body = rule(read("../../mobile/mobile.css"), "body.remote-ui .chat-dock > .chat-approval");
    expect(body).toContain("max-height");
    expect(body).not.toContain("--chat-overlay-room");
  });
});
