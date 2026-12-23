import { test } from "node:test";
import assert from "node:assert/strict";
import { ISSUE_TITLE, check, decide, versionFromTitle } from "./winget-sync.mjs";

const pull = (version, extra = {}) => ({ url: `pr/${version}`, state: "open", merged: false, labels: [], version, ...extra });
const closed = { state: "closed" };
const merged = { state: "closed", merged: true };

test("从 PR 标题取版本，别的包不认", () => {
  assert.equal(versionFromTitle("New package: larrygogo.Meowo version 0.9.9"), "0.9.9");
  assert.equal(versionFromTitle("New version: larrygogo.Meowo version 0.10.0"), "0.10.0");
  assert.equal(versionFromTitle("New version: someone.Else version 0.9.9"), null);
  assert.equal(versionFromTitle("Update larrygogo.Meowo"), null);
});

test("收录前：在排队就等，没有排队的 PR 就提醒", () => {
  assert.deepEqual(decide({ listed: null, latest: "0.9.12", pulls: [pull("0.9.9")] }), { submit: null, problems: [] });
  const r = decide({ listed: null, latest: "0.9.12", pulls: [pull("0.9.9", closed)] });
  assert.equal(r.submit, null);
  assert.match(r.problems[0], /pr\/0\.9\.9/);
});

test("收录后：落后就补最新版，按数值比较版本", () => {
  const first = pull("0.9.9", merged);
  assert.equal(decide({ listed: "0.9.9", latest: "0.9.12", pulls: [first] }).submit, "0.9.12");
  assert.equal(decide({ listed: "0.9.9", latest: "0.9.9", pulls: [first] }).submit, null);
  assert.equal(decide({ listed: "0.10.0", latest: "0.9.12", pulls: [] }).submit, null);
  assert.equal(decide({ listed: "0.9.9", latest: "0.9.12", pulls: [pull("0.9.11"), first] }).submit, "0.9.12", "旧版本的 PR 不挡新版");
});

test("同一版本不重复提交；被关过的改为提醒", () => {
  assert.deepEqual(decide({ listed: "0.9.9", latest: "0.9.12", pulls: [pull("0.9.12")] }), { submit: null, problems: [] });
  assert.equal(decide({ listed: "0.9.9", latest: "0.9.12", pulls: [pull("0.9.12", merged)] }).submit, null);
  const r = decide({ listed: "0.9.9", latest: "0.9.12", pulls: [pull("0.9.12", closed)] });
  assert.equal(r.submit, null);
  assert.equal(r.problems.length, 1);
});

test("等我们回应的标签要提醒，普通标签和已关闭的不提醒", () => {
  const labels = ["Needs-Author-Feedback", "New-Package"];
  assert.match(decide({ listed: null, latest: "0.9.9", pulls: [pull("0.9.9", { labels })] }).problems[0], /Needs-Author-Feedback/);
  assert.deepEqual(decide({ listed: null, latest: "0.9.9", pulls: [pull("0.9.9", { labels: ["Validation-Completed"] })] }).problems, []);
  assert.deepEqual(decide({ listed: "0.9.9", latest: "0.9.9", pulls: [pull("0.9.8", { ...closed, labels })] }).problems, []);
});

// ── check() 的端到端场景：注入假 gh，不碰真实 GitHub ──
const WORKFLOW = '$wcVersion = "1.0.0.0"';
const quiet = { log() {} };

function fakeGh({ listed = null, listError = "HTTP 404", latest = "0.9.12", items = [item("0.9.9")], tool = "1.0.0.0", issue = null, others = [], incomplete = false } = {}) {
  const writes = [];
  const gh = (args) => {
    const line = args.join(" ");
    if (line.includes("winget-create/releases/latest") && !tool) throw new Error("HTTP 502");
    if (line.includes("winget-create/releases/latest")) return JSON.stringify({ tag_name: `v${tool}`, assets: [{ name: "wingetcreate.exe", digest: "sha256:abc" }] });
    if (line.includes("releases/latest")) return JSON.stringify({ tag_name: `v${latest}` });
    if (line.includes("/contents/")) {
      if (!listed) throw Object.assign(new Error("gh failed"), { stderr: listError });
      return JSON.stringify(listed.map((name) => ({ type: "dir", name })));
    }
    if (line.includes("search/issues")) return JSON.stringify({ incomplete_results: incomplete, items: others });
    if (line.includes("winget-pkgs/issues")) return JSON.stringify(items);
    if (line.includes("{repo}/issues") && line.includes("creator=github-actions[bot]")) return JSON.stringify(issue ? [issue] : []);
    if (args[0] === "issue") {
      writes.push(args);
      return "";
    }
    throw new Error(`unexpected ${line}`);
  };
  return { gh, writes, verbs: () => writes.map((w) => w[1]) };
}
const item = (version, state = "open", labels = []) => ({
  html_url: `pr/${version}`, state, labels: labels.map((name) => ({ name })), pull_request: { merged_at: null },
  title: `New package: larrygogo.Meowo version ${version}`,
});

test("check：排队中不提交也不写 issue；收录后取最高版本来比", () => {
  let f = fakeGh({ items: [item("0.9.9")] });
  assert.equal(check(f.gh, WORKFLOW, quiet).submit, null);
  assert.deepEqual(f.writes, []);
  f = fakeGh({ listed: ["0.9.9", "0.9.10"], latest: "0.9.10" });
  assert.equal(check(f.gh, WORKFLOW, quiet).submit, null);
  f = fakeGh({ listed: ["0.9.9"] });
  assert.equal(check(f.gh, WORKFLOW, quiet).submit, "0.9.12");
});

test("check：读取失败或读到空列表时报错，不误报没收录", () => {
  for (const f of [fakeGh({ listError: "HTTP 502: Bad Gateway" }), fakeGh({ items: [] })]) {
    assert.throws(() => check(f.gh, WORKFLOW, quiet));
    assert.deepEqual(f.writes, []);
  }
});

test("check：issue 新建一次，内容没变不打扰，变了才评论，恢复后关闭", () => {
  const bad = [item("0.9.9", "open", ["Needs-Author-Feedback"])];
  let f = fakeGh({ items: bad });
  check(f.gh, WORKFLOW, quiet);
  assert.deepEqual(f.verbs(), ["create"]);
  const body = f.writes[0][f.writes[0].indexOf("--body") + 1];

  const issue = { number: 7, title: ISSUE_TITLE, body: body.replace(/\n/g, "\r\n") };
  f = fakeGh({ items: bad, issue });
  check(f.gh, WORKFLOW, quiet);
  assert.deepEqual(f.verbs(), []);
  f = fakeGh({ items: bad, issue: { ...issue, body: "旧内容" } });
  check(f.gh, WORKFLOW, quiet);
  assert.deepEqual(f.verbs(), ["edit", "comment"]);
  f = fakeGh({ items: [item("0.9.9")], issue });
  check(f.gh, WORKFLOW, quiet);
  assert.deepEqual(f.verbs(), ["close"]);
  f = fakeGh({ listed: ["0.9.9"], issue });
  assert.equal(check(f.gh, WORKFLOW, quiet).submit, "0.9.12");
  assert.deepEqual(f.verbs(), [], "提交结果出来前不关");
});

test("check：提交工具出新版时提醒，带上新哈希", () => {
  const f = fakeGh({ items: [item("0.9.9")], tool: "2.0.0.0" });
  check(f.gh, WORKFLOW, quiet);
  assert.match(f.writes[0].join(" "), /2\.0\.0\.0.*sha256:abc/);
});

test("check：别人已提交同一版本就不再提交，搜索不完整时报错", () => {
  const listed = ["0.9.9"];
  assert.equal(check(fakeGh({ listed, others: [item("0.9.12")] }).gh, WORKFLOW, quiet).submit, null);
  assert.equal(check(fakeGh({ listed, others: [item("0.9.11")] }).gh, WORKFLOW, quiet).submit, "0.9.12");
  assert.throws(() => check(fakeGh({ listed, incomplete: true }).gh, WORKFLOW, quiet));
});

test("check：试用版漏标预发布时报错，不提交", () => {
  assert.throws(() => check(fakeGh({ listed: ["0.9.9"], latest: "0.10.0-beta.1" }).gh, WORKFLOW, quiet), /不是正式版/);
});

test("check：查不到工具新版不挡提交；不提交时报错，不误关 issue", () => {
  assert.equal(check(fakeGh({ listed: ["0.9.9"], tool: null }).gh, WORKFLOW, quiet).submit, "0.9.12");
  const f = fakeGh({ tool: null, issue: { number: 7, title: ISSUE_TITLE, body: "x" } });
  assert.throws(() => check(f.gh, WORKFLOW, quiet));
  assert.deepEqual(f.writes, []);
});

test("check：要提交时把其他问题交出来，供提交失败时一起写进 issue", () => {
  const f = fakeGh({ listed: ["0.9.9"], items: [item("0.9.11", "open", ["Needs-Author-Feedback"])] });
  const r = check(f.gh, WORKFLOW, quiet);
  assert.equal(r.submit, "0.9.12");
  assert.match(r.problems[0], /pr\/0\.9\.11/);
  assert.deepEqual(f.writes, []);
});
