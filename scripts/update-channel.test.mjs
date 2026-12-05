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
