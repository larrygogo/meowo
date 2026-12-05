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
import { mkdtempSync, readFileSync, existsSync } from "node:fs";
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

function gh(args, opts = {}) {
  return execFileSync("gh", args, { encoding: "utf8", stdio: ["ignore", "pipe", opts.quiet ? "ignore" : "inherit"] });
}

function tryGh(args) {
  try {
    return gh(args, { quiet: true });
  } catch {
    return null;
  }
}

function main(argv) {
  const tag = argv[0];
  if (!tag) {
    console.error("用法：node scripts/update-channel.mjs <tag>");
    return 2;
  }
  // 仓库里还有别的 release（屏幕状态规则包、通道条目本身），不是 vX.Y.Z 的一律不管。
  if (!tag.startsWith("v") || !parseVersion(tag.slice(1))) {
    console.log(`跳过 ${tag}：不是应用版本的 tag`);
    return 0;
  }
  const info = JSON.parse(gh(["release", "view", tag, "--json", "isDraft"]));
  if (info.isDraft) {
    console.error(`::error::${tag} 还是草稿，清单里的下载地址对外是 404。先在 Releases 点 Publish`);
    return 1;
  }

  const work = mkdtempSync(join(tmpdir(), "update-channel-"));
  const newDir = join(work, "new");
  gh(["release", "download", tag, "--pattern", "latest.json", "--dir", newDir]);
  const candidate = JSON.parse(readFileSync(join(newDir, "latest.json"), "utf8"));
  if (candidate.version !== tag.slice(1)) {
    console.error(`::error::${tag} 的 latest.json 写的是 ${candidate.version}，和 tag 对不上`);
    return 1;
  }

  // 通道条目第一次用时自建。--latest=false：它绝不能变成 latest，否则正式通道
  // （releases/latest/download/latest.json）会去读这个条目。
  if (tryGh(["release", "view", CHANNEL_TAG, "--json", "tagName"]) === null) {
    console.log(`建立 ${CHANNEL_TAG} 条目`);
    gh([
      "release", "create", CHANNEL_TAG,
      "--prerelease", "--latest=false",
      "--target", process.env.GITHUB_SHA || "main",
      "--title", "试用通道（自动维护）",
      "--notes", "Meowo 试用通道的更新清单，由 update-channel workflow 维护。请到具体版本的 Release 下载安装包。",
    ]);
  }

  const curDir = join(work, "cur");
  tryGh(["release", "download", CHANNEL_TAG, "--pattern", "latest.json", "--dir", curDir]);
  const curFile = join(curDir, "latest.json");
  const current = existsSync(curFile) ? JSON.parse(readFileSync(curFile, "utf8")).version : null;

  if (!shouldUpdateChannel(current, candidate.version)) {
    console.log(`试用通道已是 ${current}，不用 ${candidate.version} 覆盖`);
    return 0;
  }
  gh(["release", "upload", CHANNEL_TAG, join(newDir, "latest.json"), "--clobber"]);
  console.log(`试用通道：${current ?? "（空）"} → ${candidate.version}`);
  return 0;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  process.exitCode = main(process.argv.slice(2));
}
