import { describe, expect, it } from "vitest";
import { withInlineCsp } from "./client";

describe("withInlineCsp", () => {
  it("剥离仅 HTTP 有效的 frame-ancestors 和 sandbox 指令，并插入到 doctype 之后", () => {
    const html = "<!doctype html><html><body>hi</body></html>";
    const header =
      "default-src 'none'; script-src 'unsafe-inline'; connect-src 'none'; frame-ancestors 'self'; sandbox allow-scripts";
    const out = withInlineCsp(html, header);
    expect(out.startsWith("<!doctype html><meta http-equiv=\"Content-Security-Policy\" content=\"")).toBe(true);
    expect(out).toContain("default-src 'none'");
    expect(out).toContain("script-src 'unsafe-inline'");
    expect(out).toContain("connect-src 'none'");
    expect(out).not.toContain("frame-ancestors");
    expect(out).not.toContain("sandbox allow-scripts");
    expect(out.endsWith("<html><body>hi</body></html>")).toBe(true);
  });

  it("服务端未带 CSP 时回退到默认严格策略", () => {
    const out = withInlineCsp("<div>ok</div>", null);
    expect(out).toContain("default-src 'none'");
    expect(out).toContain("connect-src 'none'");
    expect(out).toContain("<div>ok</div>");
  });
});
