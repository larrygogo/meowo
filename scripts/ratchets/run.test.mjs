// 棘轮规则本身的正反例：规则判错了，基线就会漏掉或误伤。
import { test } from "node:test";
import assert from "node:assert/strict";
import { countLines, isTestFile, vagueEntry } from "./run.mjs";

test("模糊文件名：认出 helpers / utils / misc 及其变体", () => {
  for (const f of [
    "app/src/utils.ts",
    "app/src/views/sticker/helpers.ts",
    "app/src/views/sticker/helpers.test.ts",
    "app/src-tauri/src/lead_native/probe_util.rs",
    "app/src/stringUtils.ts",
    "app/src/misc/index.ts",
    "app/src/utilsFoo.ts",
  ]) {
    assert.ok(vagueEntry(f), f);
  }
  assert.equal(vagueEntry("app/src/misc/index.ts"), "app/src/misc");
});

test("模糊文件名：不误伤含这些字母的正常名字", () => {
  for (const f of [
    "app/src/utility.ts",
    "app/src-tauri/src/fsutil.rs",
    "app/src/miscount.ts",
    "app/src/heliport.ts",
    "app/src/views/Settings.tsx",
  ]) {
    assert.equal(vagueEntry(f), null, f);
  }
});

test("行数：Rust 不数内联测试模块，空行不算", () => {
  const rs = "fn a() {}\n\nfn b() {}\n#[cfg(test)]\nmod tests {\n  fn t() {}\n}\n";
  assert.equal(countLines("x.rs", rs), 2);
  assert.equal(countLines("x.ts", "a\n\nb\n#[cfg(test)]\n"), 3);
});

test("测试文件不计行数", () => {
  assert.ok(isTestFile("app/src/foo.test.tsx"));
  assert.ok(isTestFile("app/src-tauri/crates/meowo-agent/tests/real.rs"));
  assert.ok(isTestFile("app/src-tauri/src/acp/tests.rs"));
  assert.ok(!isTestFile("app/src/foo.tsx"));
  assert.ok(!isTestFile("app/src-tauri/src/testing_mode.rs"));
});
