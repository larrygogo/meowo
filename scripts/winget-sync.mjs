#!/usr/bin/env node
// winget 收录对账：比较「winget-pkgs 已收录的版本」和「本仓库最新正式版」，决定要不要提交更新，
// 需要人处理时在本仓库开一条 issue。由 .github/workflows/winget.yml 每天和每次发版时调用。
// 用法：node scripts/winget-sync.mjs check           对账；把 submit、version 写进 GITHUB_OUTPUT
//       node scripts/winget-sync.mjs submit-failed   提交失败后开 issue
//
// 为什么每天对账，而不是只在发版时提交：首次收录要排队几周到两个多月，期间会继续发版；
// 收录是别人仓库里的事件，触发不了这里的 workflow。只在发版那一刻提交的话，收录后不会补上中间的版本。
// 首个收录 PR（microsoft/winget-pkgs#417177）还因为没人看到「等作者回应」而被自动关闭，所以同时盯标签。
import { execFileSync } from "node:child_process";
import { appendFileSync, readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
import { compareVersions, parseVersion } from "./update-channel.mjs";

export const PACKAGE_ID = "larrygogo.Meowo";
export const ISSUE_TITLE = "winget 收录需要处理";
const PKGS_REPO = "microsoft/winget-pkgs";
const MANIFEST_DIR = "manifests/l/larrygogo/Meowo";
// 出现这些标签说明在等我们，一直不处理会被机器人关闭。具体的校验错误标签都会连带加上 Needs-Author-Feedback。
const WAITING_ON_US = ["Needs-Author-Feedback", "Changes-Requested", "No-Recent-Activity", "Needs-CLA"];

export function realGh(args) {
  return execFileSync("gh", args, { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });
}

const isNotFound = (error) => /HTTP 404/i.test(String(error?.stderr ?? error?.message ?? ""));
const newest = (versions) => versions.reduce((a, b) => (a === null || compareVersions(b, a) > 0 ? b : a), null);

/** 标题形如「New version: larrygogo.Meowo version 1.2.3」，不是本包的返回 null。 */
export function versionFromTitle(title) {
  const words = title.split(/\s+/);
  const version = words[words.indexOf("version", words.indexOf(PACKAGE_ID)) + 1];
  return words.includes(PACKAGE_ID) && version && parseVersion(version) ? version : null;
}

/** 纯判断：listed 是已收录的最高版本（没收录为 null），pulls 是本包的全部 PR（新的在前）。 */
export function decide({ listed, latest, pulls }) {
  const open = pulls.filter((p) => p.state === "open");
  const problems = open.flatMap((p) => {
    const labels = p.labels.filter((l) => WAITING_ON_US.includes(l));
    return labels.length ? [`${p.url} 在等我们处理（${labels.join("、")}）。一直不回应会被自动关闭。`] : [];
  });
  if (listed === null) {
    // 首次收录只能走新包 PR，update 命令用不了；排队期间什么都不用做。
    if (!open.length) {
      problems.push(`Meowo 还没有被 winget 收录，也没有正在排队的收录 PR${pulls[0] ? `（最近一个是 ${pulls[0].url}）` : ""}。需要重新提交，步骤见 docs/winget.md。`);
    }
    return { submit: null, problems };
  }
  if (compareVersions(latest, listed) <= 0) return { submit: null, problems };
  const same = pulls.filter((p) => p.version === latest);
  if (same.some((p) => p.state === "open" || p.merged)) return { submit: null, problems };
  if (same.length) {
    // 同一版本被关过就不再自动重交：原因没解决时，每天重交只会给对方仓库制造垃圾 PR。
    problems.push(`${latest} 的更新 PR 没有合并就被关闭了：${same[0].url}。查明原因后手动重新提交，步骤见 docs/winget.md。`);
    return { submit: null, problems };
  }
  return { submit: latest, problems };
}

function readState(gh) {
  const release = JSON.parse(gh(["api", "repos/{owner}/{repo}/releases/latest"]));
  const latest = release.tag_name.replace(/^v/, "");
  // 试用版漏标成预发布时也会出现在 releases/latest，不能投到 winget。
  if (parseVersion(latest)?.beta !== null) throw new Error(`releases/latest 不是正式版：${release.tag_name}`);

  // 只有明确的 404 才算没收录，网络错误和限流照常抛出，避免误报。
  let listed = null;
  try {
    const entries = JSON.parse(gh(["api", `repos/${PKGS_REPO}/contents/${MANIFEST_DIR}`]));
    listed = newest(entries.filter((e) => e.type === "dir" && parseVersion(e.name)).map((e) => e.name));
  } catch (error) {
    if (!isNotFound(error)) throw error;
  }

  const found = JSON.parse(gh(["api", "-X", "GET", `repos/${PKGS_REPO}/issues`, "-f", "creator=larrygogo", "-f", "state=all", "-f", "per_page=100"]));
  const pulls = found
    .filter((i) => i.pull_request)
    .map((i) => ({
      url: i.html_url,
      state: i.state,
      merged: Boolean(i.pull_request?.merged_at),
      labels: i.labels.map((l) => l.name),
      version: versionFromTitle(i.title),
    }))
    .filter((p) => p.version);
  // 历史上一定有收录 PR，读到空的说明没读全。令牌缺 pull-requests: read 时 GitHub 不报错，只把 PR 从
  // 结果里去掉（2026-12-22 在 Actions 上实测），不拦会误报成「没有排队的 PR」。
  if (!pulls.length) throw new Error("没有读到任何 Meowo 的收录 PR，检查令牌有没有 pull-requests: read 权限");
  return { listed, latest, pulls };
}

/** 别人也可以给 winget 提交 Meowo 的更新。同一版本已有打开的 PR 时返回它的链接。 */
function openPullByAnyone(gh, version) {
  const query = `repo:${PKGS_REPO} is:pr is:open ${PACKAGE_ID} in:title`;
  const found = JSON.parse(gh(["api", "-X", "GET", "search/issues", "-f", `q=${query}`, "-f", "per_page=100"]));
  if (found.incomplete_results) throw new Error("GitHub 搜索结果不完整，这次不提交");
  return found.items.find((i) => versionFromTitle(i.title) === version)?.html_url ?? null;
}

/** workflow 里固定的 wingetcreate 版本落后时返回提醒。旧工具生成的清单格式会被停用。 */
function toolProblem(gh, workflow) {
  const pinned = /\$wcVersion = "([^"]+)"/.exec(workflow)?.[1];
  if (!pinned) throw new Error("winget.yml 里找不到 $wcVersion");
  const release = JSON.parse(gh(["api", "repos/microsoft/winget-create/releases/latest"]));
  const current = release.tag_name.replace(/^v/, "");
  if (current === pinned) return [];
  const digest = release.assets.find((a) => a.name === "wingetcreate.exe")?.digest ?? "未提供";
  return [`提交工具 wingetcreate 出了 ${current}，winget.yml 里还是 ${pinned}。升级时同时改版本和哈希（${digest}）。`];
}

/** 全部问题共用一条 issue：内容变了才评论提醒，没变不打扰，解决后关闭。 */
export function syncIssue(problems, gh) {
  // 不用 gh issue list --author：它查不到机器人开的 issue（2026-12-22 实测返回空），会关不掉旧的、天天新建。
  const issues = JSON.parse(gh(["api", "-X", "GET", "repos/{owner}/{repo}/issues", "-f", "state=open", "-f", "creator=github-actions[bot]", "-f", "per_page=100"]));
  const issue = issues.find((i) => i.title === ISSUE_TITLE);
  if (!problems.length) {
    if (issue) gh(["issue", "close", String(issue.number), "--comment", "已恢复正常，自动关闭。"]);
    return;
  }
  const body = `${problems.map((p) => `- ${p}`).join("\n")}\n\n由 winget workflow 自动维护，解决后会自动关闭。`;
  if (!issue) {
    gh(["issue", "create", "--title", ISSUE_TITLE, "--body", body, "--assignee", process.env.GITHUB_REPOSITORY_OWNER || "@me"]);
  } else if (issue.body.replace(/\r\n/g, "\n").trim() !== body) {
    gh(["issue", "edit", String(issue.number), "--body", body]);
    gh(["issue", "comment", String(issue.number), "--body", body]);
  }
}

export function check(gh, workflow, log = console) {
  const state = readState(gh);
  let { submit, problems } = decide(state);
  const existing = submit && openPullByAnyone(gh, submit);
  if (existing) {
    log.log(`${submit} 已有人提交：${existing}`);
    submit = null;
  }
  try {
    problems.push(...toolProblem(gh, workflow));
  } catch (error) {
    // 查工具新版只是附带提醒，查不到不能挡住提交。不提交时照常报错，免得把已有的提醒误关。
    if (submit === null) throw error;
    log.log(`::warning::没查到 wingetcreate 的最新版本：${error.message}`);
  }
  log.log(`已收录：${state.listed ?? "无"}；最新正式版：${state.latest}；${submit ? `提交 ${submit}` : "不用提交"}`);
  for (const p of problems) log.log(`::warning::${p}`);
  // 马上要提交时先不动 issue：提交失败会由 submit-failed 写，两边都写会天天互相改、天天评论。
  // 提交成功的话，下一轮对账再关。
  if (submit === null) syncIssue(problems, gh);
  return { submit, problems };
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  const command = process.argv[2];
  if (command === "check") {
    const workflow = readFileSync(new URL("../.github/workflows/winget.yml", import.meta.url), "utf8");
    const { submit, problems } = check(realGh, workflow);
    if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, `submit=${submit !== null}\nversion=${submit ?? ""}\nproblems=${JSON.stringify(problems)}\n`);
  } else if (command === "submit-failed") {
    // 不写运行链接：每天失败一次链接就变一次，会天天评论。
    // 带上对账时发现的其他问题，不然会被这条盖掉。
    const others = JSON.parse(process.env.PROBLEMS || "[]");
    syncIssue([`向 winget 提交 ${process.env.VERSION} 失败，每天会自动重试。日志在 Actions 的 winget 里；常见原因是 WINGET_PAT 过期或提交工具过旧。`, ...others], realGh);
  } else {
    console.error("用法：node scripts/winget-sync.mjs check | submit-failed");
    process.exitCode = 2;
  }
}
