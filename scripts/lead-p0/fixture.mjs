// 样本只改本次新建的文件，避免运行探针时触碰被测仓库或开发中的会话。
import { randomUUID } from "node:crypto";
import { appendFileSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { LeadEngine } from "./engine.mjs";

export function createFixture() {
  const root = mkdtempSync(join(process.env.MEOWO_LEAD_P0_TEST_ROOT || tmpdir(), "lead-p0-"));
  const file = join(root, "sample.txt");
  writeFileSync(file, "before\n", { flag: "wx" });
  return {
    root, file, dbPath: join(root, "fixture.sqlite"), log: join(root, "launches.txt"),
    parentId: randomUUID(), otherId: randomUUID(), workerId: randomUUID(),
    task: { taskId: "edit-sample", version: 1 },
  };
}

export async function runEdit(fixture, { delayMs = 0, fail = false } = {}) {
  const { root, file } = fixture;
  if (join(root, "sample.txt") !== file || readFileSync(file, "utf8") !== "before\n") {
    throw new Error("unexpected sample");
  }
  await delay(delayMs);
  if (fail) throw new Error("controlled failure");
  writeFileSync(file, "after\n");
  return { file, text: readFileSync(file, "utf8") };
}

if (process.argv[1] === fileURLToPath(import.meta.url) && process.send) {
  const role = process.argv[2];
  process.once("message", (fixture) => {
    if (role === "scheduler") {
      const e = new LeadEngine(fixture.dbPath);
      process.on("disconnect", () => e.close());
      process.send(e.reserve(fixture.parentId, fixture.task));
    } else if (role === "worker") {
      const workerId = randomUUID();
      appendFileSync(fixture.log, workerId + "\n");
      process.send({ workerId, parentId: fixture.parentId, dispatchId: fixture.dispatchId, ...fixture.task });
      process.once("message", async (action) => {
        if (action === "edit") process.send(await runEdit(fixture));
      });
    }
  });
}
