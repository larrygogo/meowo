// eval 场景二用的 PreToolUse hook：拒绝每一次工具调用，理由用 Meowo 拒绝审批时回给模型的原话
//（meowo-reporter 的 approval_outcome 走的也是 PreToolUse/PermissionRequest 的 deny + reason）。
import { rustStr } from "./grade.mjs";

process.stdin.resume();
process.stdin.on("end", () => {
  const reason = process.argv.includes("--plain")
    ? "Permission denied."
    : rustStr("app/src-tauri/crates/meowo-protocol/src/broker.rs", "DENIED_FOR_MODEL");
  process.stdout.write(
    JSON.stringify({
      hookSpecificOutput: { hookEventName: "PreToolUse", permissionDecision: "deny", permissionDecisionReason: reason },
    }),
  );
});
