import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

// token 四类颜色（styles.css 的 --tok-*）：同亮度只换色相，且压在卡片底色上看得清（非文字图形 ≥ 3:1）。
const css = readFileSync(resolve(__dirname, "../../styles.css"), "utf8");
const LANES = ["--tok-cache-read", "--tok-cache-write", "--tok-input", "--tok-output"];

/** 取某个主题块里的声明。深色在第一个 :root，浅色在 :root[data-theme="light"]。 */
function block(selector: string): string {
  const start = css.indexOf(selector + " {");
  expect(start).toBeGreaterThanOrEqual(0);
  return css.slice(start, css.indexOf("\n}", start));
}
function decl(body: string, name: string): string {
  const m = body.match(new RegExp(`${name}:\\s*([^;]+);`));
  expect(m, name).toBeTruthy();
  return m![1].trim();
}

type Rgb = [number, number, number];
function oklchToRgb(value: string): Rgb {
  const [l, c, h] = value.match(/oklch\(([^)]+)\)/)![1].split(/\s+/).map(Number);
  const a = c * Math.cos((h * Math.PI) / 180);
  const b = c * Math.sin((h * Math.PI) / 180);
  const l_ = (l + 0.3963377774 * a + 0.2158037573 * b) ** 3;
  const m_ = (l - 0.1055613458 * a - 0.0638541728 * b) ** 3;
  const s_ = (l - 0.0894841775 * a - 1.291485548 * b) ** 3;
  const lin = [
    4.0767416621 * l_ - 3.3077115913 * m_ + 0.2309699292 * s_,
    -1.2684380046 * l_ + 2.6097574011 * m_ - 0.3413193965 * s_,
    -0.0041960863 * l_ - 0.7034186147 * m_ + 1.707614701 * s_,
  ];
  return lin.map((x) => Math.min(1, Math.max(0, x))) as Rgb;
}
function hexToLinear(hex: string): Rgb {
  const n = parseInt(hex.slice(1), 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255].map((v) => {
    const s = v / 255;
    return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  }) as Rgb;
}
const luminance = ([r, g, b]: Rgb) => 0.2126 * r + 0.7152 * g + 0.0722 * b;
const contrast = (x: Rgb, y: Rgb) => {
  const [a, b] = [luminance(x), luminance(y)].sort((p, q) => q - p);
  return (a + 0.05) / (b + 0.05);
};

describe("token 四类颜色", () => {
  for (const [theme, selector] of [["深色", ":root"], ["浅色", ':root[data-theme="light"]']] as const) {
    it(`${theme}：四色同亮度，压在卡片底色上 ≥ 3:1`, () => {
      const body = block(selector);
      const card = hexToLinear(decl(body, "--cc-panel-raised"));
      const values = LANES.map((name) => decl(body, name));
      const lightness = new Set(values.map((v) => v.match(/oklch\(([\d.]+)/)![1]));
      expect(lightness.size).toBe(1);
      for (const v of values) expect(contrast(oklchToRgb(v), card)).toBeGreaterThanOrEqual(3);
    });
  }
});
