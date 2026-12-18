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
  const rs = "fn a() {}\n\nfn b() {}\n#[cfg(test)]\nmod tests {\n  fn t() { let s = \"}\"; }\n}\n";
  assert.equal(countLines("x.rs", rs), 2);
  assert.equal(countLines("x.ts", "a\n\nb\n#[cfg(test)]\n"), 3);
  // 中间隔着别的属性也认
  assert.equal(countLines("x.rs", "fn a() {}\n#[cfg(test)]\n#[allow(dead_code)]\nmod t {\n fn x() {}\n}\n"), 1);
});

test("行数：开头一行 #[cfg(test)] 绕不过去，测试模块后面的代码照数", () => {
  const body = Array.from({ length: 10 }, (_, i) => `pub const C${i}: u8 = ${i};`).join("\n");
  assert.equal(countLines("x.rs", `#[cfg(test)]\nuse std::fmt::Debug;\n${body}\n`), 12);
  assert.equal(countLines("x.rs", `#[cfg(test)]\nmod a {\n fn t() {}\n}\n${body}\n`), 10);
  assert.equal(countLines("x.rs", `#[cfg(test)]\nmod tests;\n${body}\n`), 12);
  // 测试模块里括号配不上（块注释里的 {）：整块照数，后面的代码不会被吞掉
  assert.equal(countLines("x.rs", `#[cfg(test)]\nmod t {\n /* { */\n}\n${body}\n`), 14);
});

test("测试文件不计行数", () => {
  assert.ok(isTestFile("app/src/foo.test.tsx"));
  assert.ok(isTestFile("app/src-tauri/crates/meowo-agent/tests/real.rs"));
  assert.ok(isTestFile("app/src-tauri/src/acp/tests.rs"));
  assert.ok(isTestFile("app/src-tauri/src/acp/option_tests.rs"));
  assert.ok(!isTestFile("app/src-tauri/src/probe_redteam.rs"), "probe 不豁免");
  assert.ok(!isTestFile("app/src-tauri/src/session_test.rs"), "单数 test 不豁免");
  assert.ok(!isTestFile("app/src-tauri/src/test.rs"));
  assert.ok(!isTestFile("app/src/foo.tsx"));
  assert.ok(!isTestFile("app/src-tauri/src/testing_mode.rs"));
});
