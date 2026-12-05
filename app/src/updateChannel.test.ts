import { describe, expect, it } from "vitest";
import { effectiveChannel, updateKind } from "./updateChannel";

describe("effectiveChannel", () => {
  it("没设过时跟随当前装的版本", () => {
    expect(effectiveChannel(null, "0.9.0-beta.2")).toBe("beta");
    expect(effectiveChannel(undefined, "0.8.8")).toBe("stable");
  });
  it("显式设置优先，怪值当没设过", () => {
    expect(effectiveChannel("stable", "0.9.0-beta.2")).toBe("stable");
    expect(effectiveChannel("beta", "0.8.8")).toBe("beta");
    expect(effectiveChannel("nightly", "0.8.8")).toBe("stable");
  });
});

describe("updateKind", () => {
  it("区分回退、试用版、转正、普通新版本", () => {
    expect(updateKind("0.8.8", "0.9.0-beta.2", true)).toBe("rollback");
    expect(updateKind("0.9.0-beta.3", "0.8.8", false)).toBe("beta");
    expect(updateKind("0.9.0-beta.3", "0.9.0-beta.2", false)).toBe("beta");
    expect(updateKind("0.9.0", "0.9.0-beta.2", false)).toBe("promoted");
    expect(updateKind("0.8.9", "0.8.8", false)).toBe("stable");
  });
});
