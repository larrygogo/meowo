// 更新通道的前端判定，与后端 update_channel.rs 同口径（规范见 docs/releasing.md）。
// 版本号只有 X.Y.Z 与 X.Y.Z-beta.N 两种（release.yml 校验），带「-」即试用版。

export type UpdateChannel = "stable" | "beta";

export function isPrerelease(version: string): boolean {
  return version.includes("-");
}

/** 实际生效的通道：没设过时按当前装的版本推断（手动装了试用版 = 想继续收试用版）。 */
export function effectiveChannel(setting: string | null | undefined, currentVersion: string): UpdateChannel {
  if (setting === "beta" || setting === "stable") return setting;
  return isPrerelease(currentVersion) ? "beta" : "stable";
}

/** 更新窗口标题按哪种情况说：回到正式版 / 新试用版 / 试用版转正 / 普通新版本。 */
export type UpdateKind = "rollback" | "beta" | "promoted" | "stable";

export function updateKind(newVersion: string, currentVersion: string, rollback: boolean): UpdateKind {
  if (rollback) return "rollback";
  if (isPrerelease(newVersion)) return "beta";
  // 当前是试用版、收到的是正式版：这是转正，单独说清楚，免得试用用户以为又来了一个试用版。
  if (isPrerelease(currentVersion)) return "promoted";
  return "stable";
}
