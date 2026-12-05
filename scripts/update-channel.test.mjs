import { test } from "node:test";
import assert from "node:assert/strict";
import { compareVersions, parseVersion, shouldUpdateChannel } from "./update-channel.mjs";

test("只认 X.Y.Z 与 X.Y.Z-beta.N", () => {
  assert.ok(parseVersion("0.9.0"));
  assert.ok(parseVersion("0.9.0-beta.12"));
  for (const bad of ["0.9", "v0.9.0", "0.9.0-rc.1", "0.9.0-beta", "0.9.0-beta.1.2", "0.9.0+build"]) {
    assert.equal(parseVersion(bad), null, bad);
  }
  assert.throws(() => compareVersions("0.9.0-rc.1", "0.9.0"));
});

test("版本比较：数值比、正式版比同号试用版新", () => {
  assert.ok(compareVersions("0.9.0-beta.10", "0.9.0-beta.9") > 0);
  assert.ok(compareVersions("0.9.0", "0.9.0-beta.9") > 0);
  assert.ok(compareVersions("0.10.0-beta.1", "0.9.9") > 0);
  assert.ok(compareVersions("0.8.9", "0.9.0-beta.2") < 0);
  assert.equal(compareVersions("0.9.0-beta.2", "0.9.0-beta.2"), 0);
});

test("试用清单只升不降", () => {
  assert.ok(shouldUpdateChannel(null, "0.9.0-beta.2"), "条目刚建、还没有清单");
  assert.ok(shouldUpdateChannel("0.9.0-beta.2", "0.9.0-beta.3"));
  assert.ok(shouldUpdateChannel("0.9.0-beta.3", "0.9.0"), "转正也进试用通道");
  assert.ok(!shouldUpdateChannel("0.9.0-beta.2", "0.8.9"), "晚发的旧补丁不覆盖");
  assert.ok(!shouldUpdateChannel("0.9.0-beta.2", "0.9.0-beta.2"), "重跑同一版本不重传");
});

// ── sync() 的端到端场景：注入假 gh，不碰真实 GitHub ──
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { sync } from "./update-channel.mjs";

function fakeGh({ candidate = "0.9.0-beta.3", channel = "0.9.0-beta.2", draft = false, channelRelease = true, channelAsset = true, channelDownloadFails = false, viewFails = false } = {}) {
  const calls = [];
  const notFound = () => Object.assign(new Error("gh failed"), { stderr: "release not found" });
  const gh = (args) => {
    calls.push(args.join(" "));
    const [a, b, tag] = args;
    if (a === "release" && b === "view" && tag === "channel-beta") {
      if (viewFails) throw Object.assign(new Error("gh failed"), { stderr: "HTTP 502: Bad Gateway" });
      if (!channelRelease) throw notFound();
      return JSON.stringify({ assets: channelAsset ? [{ name: "latest.json" }] : [] });
    }
    if (a === "release" && b === "view") return JSON.stringify({ isDraft: draft });
    if (a === "release" && b === "download") {
      const dir = args[args.indexOf("--dir") + 1];
      if (tag === "channel-beta" && channelDownloadFails) throw Object.assign(new Error("gh failed"), { stderr: "connection reset" });
      mkdirSync(dir, { recursive: true });
      writeFileSync(join(dir, "latest.json"), JSON.stringify({ version: tag === "channel-beta" ? channel : candidate }));
      return "";
    }
    if (a === "release" && (b === "upload" || b === "create")) return "";
    throw new Error("unexpected " + args.join(" "));
  };
  return { gh, calls, uploaded: () => calls.some((c) => c.startsWith("release upload channel-beta")) };
}
const quiet = { log() {}, error() {} };

test("sync：新试用版覆盖、旧补丁不覆盖、重跑不重传", () => {
  let f = fakeGh({ candidate: "0.9.0-beta.3" });
  assert.equal(sync("v0.9.0-beta.3", f.gh, quiet), 0);
  assert.ok(f.uploaded());
  f = fakeGh({ candidate: "0.8.9" });
  assert.equal(sync("v0.8.9", f.gh, quiet), 0);
  assert.ok(!f.uploaded());
  f = fakeGh({ candidate: "0.9.0-beta.2" });
  assert.equal(sync("v0.9.0-beta.2", f.gh, quiet), 0);
  assert.ok(!f.uploaded());
});

test("sync：读通道清单失败时报错，不当成空清单去覆盖", () => {
  const f = fakeGh({ candidate: "0.8.9", channelDownloadFails: true });
  assert.throws(() => sync("v0.8.9", f.gh, quiet));
  assert.ok(!f.uploaded());
  const g = fakeGh({ candidate: "0.8.9", viewFails: true });
  assert.throws(() => sync("v0.8.9", g.gh, quiet));
  assert.ok(!g.calls.some((c) => c.startsWith("release create")), "查询失败不能当成条目不存在去新建");
});

test("sync：条目不存在时自建（不设 latest）；条目在但没清单时补上", () => {
  const f = fakeGh({ channelRelease: false, candidate: "0.9.0-beta.2" });
  assert.equal(sync("v0.9.0-beta.2", f.gh, quiet), 0);
  const create = f.calls.find((c) => c.startsWith("release create channel-beta"));
  assert.ok(create && create.includes("--prerelease") && create.includes("--latest=false"));
  assert.ok(f.uploaded());
  const g = fakeGh({ channelAsset: false, candidate: "0.8.9" });
  assert.equal(sync("v0.8.9", g.gh, quiet), 0);
  assert.ok(g.uploaded());
});

test("sync：草稿、tag 与清单不符、非版本 tag", () => {
  assert.equal(sync("v0.9.0-beta.3", fakeGh({ draft: true }).gh, quiet), 1);
  assert.equal(sync("v0.9.0-beta.3", fakeGh({ candidate: "0.0.1" }).gh, quiet), 1);
  const f = fakeGh();
  for (const tag of ["agent-state-rules-engine-1", "channel-beta", "v0.9.0-rc.1"]) assert.equal(sync(tag, f.gh, quiet), 0);
  assert.equal(f.calls.length, 0);
});
