import { describe, expect, it } from "vitest";
import { codexEffortArgs, joinArgs, splitArgs } from "../../features/modelMode/launchArgs";

it("思考等级读取最后一个覆盖值，重设时保留其他参数", () => {
  const args = ["-c", "model_reasoning_effort=low", "--model", "custom", '--config=model_reasoning_effort="high"'];
  expect(codexEffortArgs(args).level).toBe("high");
  expect(codexEffortArgs(args).set("xhigh")).toEqual(["--model", "custom", "-c", "model_reasoning_effort=xhigh"]);
  expect(codexEffortArgs(args).set("")).toEqual(["--model", "custom"]);
});

describe("启动参数切分与写回", () => {
  it("写回后能原样切回来，包括结尾带反斜杠、带引号、空串", () => {
    const cases: string[][] = [
      ["--add-dir", "C:\proj\\", "--verbose"],
      ["it's C:\\", "--x"],
      ["a b", `say "hi"`, "", "\\nas\share\\"],
      ["'", '"', "\\", "\ ", "x\'y"],
    ];
    for (const args of cases) expect(splitArgs(joinArgs(args))).toEqual(args);
  });

  it("随机参数写回再切回都一致", () => {
    const alphabet = ["a", "\\", "'", '"', " ", "C:", "-", "\t"];
    let seed = 7;
    const rnd = (n: number) => { seed = (seed * 1103515245 + 12345) % 2147483648; return seed % n; };
    for (let i = 0; i < 5000; i++) {
      const args = Array.from({ length: 1 + rnd(4) }, () => Array.from({ length: rnd(6) }, () => alphabet[rnd(alphabet.length)]).join(""));
      expect(splitArgs(joinArgs(args))).toEqual(args);
    }
  });
});
