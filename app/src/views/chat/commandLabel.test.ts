import { describe, expect, it } from "vitest";
import { commandLabel } from "./commandLabel";

describe("commandLabel", () => {
  it("去掉开头切目录的一步，留下真正跑的命令", () => {
    expect(commandLabel("cd /c/Users/me/Desktop/workspace/app && cargo test --bins")).toBe("cargo test --bins");
    expect(commandLabel("cd \"C:\\Users\\me\\My Repo\" && npm test")).toBe("npm test");
    expect(commandLabel("cd /d C:\\work\\app && dir")).toBe("dir");
    expect(commandLabel("Set-Location C:\\work\\app; Get-ChildItem")).toBe("Get-ChildItem");
  });

  it("只有切目录、或不以切目录开头时原样返回", () => {
    expect(commandLabel("cd /c/Users/me")).toBe("cd /c/Users/me");
    expect(commandLabel("cd app && ")).toBe("cd app && ");
    expect(commandLabel("git status && cd app && ls")).toBe("git status && cd app && ls");
    expect(commandLabel("cd app | tee log")).toBe("cd app | tee log");
  });
});
