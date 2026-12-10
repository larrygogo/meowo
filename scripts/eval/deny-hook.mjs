// eval 场景二用的 hook：拒绝每一个权限请求，理由用 Meowo 拒绝审批时回给模型的原话。
// 走 PermissionRequest，与托管终端里 meowo-reporter 的 approval_outcome 同一条通道、同一种输出（decision.message）。
import { rustStr } from "./grade.mjs";

process.stdin.resume();
process.stdin.on("end", () => {
  const message = process.argv.includes("--plain")
    ? "Permission denied."
    : rustStr("app/src-tauri/crates/meowo-protocol/src/broker.rs", "DENIED_FOR_MODEL");
  process.stdout.write(
    JSON.stringify({
      hookSpecificOutput: { hookEventName: "PermissionRequest", decision: { behavior: "deny", message } },
    }),
  );
});
