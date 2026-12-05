#!/usr/bin/env node
// 把一个已发布版本的 updater 清单同步到试用通道（固定 tag `channel-beta` 的预发布条目）。
// 用法：node scripts/update-channel.mjs <tag>     例：node scripts/update-channel.mjs v0.9.0-beta.3
// 由 .github/workflows/update-channel.yml 在 Release 点 Publish 后调用，也可手动对某个 tag 重跑。
//
// 为什么在 Publish 时而不是构建完就同步：构建完 release 还是草稿，清单里的下载地址对外是 404，
// 试用用户会「发现新版本」却下不下来（v0.6.x 发过没挂 tag 的版本，症状相同）。
// 只升不降：从 main 晚发的旧补丁（0.8.9 晚于 0.9.0-beta.2）不覆盖试用清单；正式版也同步，
// 试用用户因此会收到转正（0.9.0 > 0.9.0-beta.N）。规范见 docs/releasing.md。
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

export const CHANNEL_TAG = "channel-beta";
// 发版规范只允许这两种版本号（release.yml 同一条正则）。
export const VERSION_RE = /^(\d+)\.(\d+)\.(\d+)(?:-beta\.(\d+))?$/;

export function parseVersion(version) {
  const m = VERSION_RE.exec(version);
  if (!m) return null;
  return { core: [Number(m[1]), Number(m[2]), Number(m[3])], beta: m[4] === undefined ? null : Number(m[4]) };
}

/** a 比 b 新返回正数，旧返回负数，相同返回 0。同号时正式版比试用版新，试用版按 N 数值比（beta.10 > beta.9）。 */
export function compareVersions(a, b) {
  const pa = parseVersion(a);
  const pb = parseVersion(b);
  if (!pa || !pb) throw new Error(`版本号不合规范：${!pa ? a : b}（只允许 X.Y.Z 或 X.Y.Z-beta.N）`);
  for (let i = 0; i < 3; i++) {
    if (pa.core[i] !== pb.core[i]) return pa.core[i] - pb.core[i];
  }
  if (pa.beta === pb.beta) return 0;
  if (pa.beta === null) return 1;
  if (pb.beta === null) return -1;
  return pa.beta - pb.beta;
}

/** 试用清单要不要换成 candidate：清单还没有（null）或 candidate 更新才换。 */
export function shouldUpdateChannel(channelVersion, candidateVersion) {
  return channelVersion == null || compareVersions(candidateVersion, channelVersion) > 0;
}

/** 真实的 gh 调用。失败时抛出的错误带 stderr 文本，sync 据此区分「条目不存在」和别的失败。 */
export function realGh(args) {
  return execFileSync("gh", args, { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });
}

const isNotFound = (error) => /release not found|HTTP 404/i.test(String(error?.stderr ?? error?.message ?? ""));

/**
 * 同步一个 tag 到试用通道。gh 由调用方注入（单测用假的）；返回进程退出码。
 * 任何读不准的情况（网络失败、限流）都直接失败，不猜：猜错的代价是试用通道被旧版本覆盖。
 */
export function sync(tag, gh = realGh, log = console) {
  // 仓库里还有别的 release（屏幕状态规则包、通道条目本身），不是 vX.Y.Z 的一律不管。
  if (!tag.startsWith("v") || !parseVersion(tag.slice(1))) {
    log.log(`跳过 ${tag}：不是应用版本的 tag`);
    return 0;
  }
  const info = JSON.parse(gh(["release", "view", tag, "--json", "isDraft"]));
  if (info.isDraft) {
    log.error(`::error::${tag} 还是草稿，清单里的下载地址对外是 404。先在 Releases 点 Publish`);
    return 1;
  }

  const work = mkdtempSync(join(tmpdir(), "update-channel-"));
  const newDir = join(work, "new");
  gh(["release", "download", tag, "--pattern", "latest.json", "--dir", newDir]);
  const candidate = JSON.parse(readFileSync(join(newDir, "latest.json"), "utf8"));
  if (candidate.version !== tag.slice(1)) {
    log.error(`::error::${tag} 的 latest.json 写的是 ${candidate.version}，和 tag 对不上`);
    return 1;
  }

  // 通道条目第一次用时自建。只有 gh 明确说「不存在」才建，别的失败照常抛出。
  // --latest=false：它绝不能变成 latest，否则正式通道（releases/latest/download/latest.json）会去读这个条目。
  let channel;
  try {
    channel = JSON.parse(gh(["release", "view", CHANNEL_TAG, "--json", "assets"]));
  } catch (error) {
    if (!isNotFound(error)) throw error;
    log.log(`建立 ${CHANNEL_TAG} 条目`);
    gh([
      "release", "create", CHANNEL_TAG,
      "--prerelease", "--latest=false",
      "--target", process.env.GITHUB_SHA || "main",
      "--title", "试用通道（自动维护）",
      "--notes", "Meowo 试用通道的更新清单，由 update-channel workflow 维护。请到具体版本的 Release 下载安装包。",
    ]);
    channel = { assets: [] };
  }

  // 只有确认条目里没有 latest.json 才当「通道是空的」。下载失败（网络抖动、限流）直接抛出，
  // 不能当成空清单：那样晚发的旧补丁会覆盖试用通道（redteam-2 问题 3）。
  let current = null;
  if ((channel.assets ?? []).some((a) => a.name === "latest.json")) {
    const curDir = join(work, "cur");
    gh(["release", "download", CHANNEL_TAG, "--pattern", "latest.json", "--dir", curDir]);
    current = JSON.parse(readFileSync(join(curDir, "latest.json"), "utf8")).version;
  }

  if (!shouldUpdateChannel(current, candidate.version)) {
    log.log(`试用通道已是 ${current}，不用 ${candidate.version} 覆盖`);
    return 0;
  }
  gh(["release", "upload", CHANNEL_TAG, join(newDir, "latest.json"), "--clobber"]);
  log.log(`试用通道：${current ?? "（空）"} → ${candidate.version}`);
  return 0;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  const tag = process.argv[2];
  if (!tag) {
    console.error("用法：node scripts/update-channel.mjs <tag>");
    process.exitCode = 2;
  } else {
    process.exitCode = sync(tag);
  }
}
