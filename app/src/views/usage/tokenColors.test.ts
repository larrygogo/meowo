import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

// token 趋势线颜色（styles.css 的 --tok-line）：深浅两套都走克制中性色，且压在卡片底色上 ≥ 3:1（非文字图形对比度）。
const css = readFileSync(resolve(__dirname, "../../styles.css"), "utf8");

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
function resolveColor(body: string, name: string): string {
  const raw = decl(body, name);
  const ref = raw.match(/^var\((--[\w-]+)\)$/);
  return ref ? resolveColor(body, ref[1]) : raw;
}

type Rgb = [number, number, number];
function hexToLinear(hex: string): Rgb {
  expect(hex).toMatch(/^#[0-9a-f]{6}$/i);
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

describe("token 趋势线颜色", () => {
  for (const [theme, selector] of [["深色", ":root"], ["浅色", ':root[data-theme="light"]']] as const) {
    it(`${theme}：--tok-line 压在卡片底色上 ≥ 3:1`, () => {
      const body = block(selector);
      const card = hexToLinear(resolveColor(body, "--cc-panel-raised"));
      const line = hexToLinear(resolveColor(body, "--tok-line"));
      expect(contrast(line, card)).toBeGreaterThanOrEqual(3);
    });
  }
});
