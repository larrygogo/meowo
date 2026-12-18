import { describe, expect, it } from "vitest";
import { readFileSync, readdirSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, join, relative } from "node:path";
import { zh } from "./zh";
import { en } from "./en";
import vocab from "./statusVocab.json";
import {
  deliveryStatusLabel, requestStatusLabel, sessionRowLabel, sessionStatusLabel, sessionToneLabels,
} from "./statusVocab";

/**
 * 状态词表守卫（验收 1、18）：同一个状态只有一个词，界面各处都从词表取。
 *
 * 三道检查，任何一道失败都说明「第二种说法」回来了：
 * 1. 字典源码（zh.ts / en.ts）里，词表的词不许再以整条字面量出现：要用就引用 `vocab.x.y`。
 * 2. 字典的成句里不许出现被收敛掉的旧说法（出错了、待审批、等待审批、已收到…）。
 * 3. 渲染代码与后端通知表里不许硬编码状态词。
 */
const I18N = dirname(fileURLToPath(import.meta.url));
const SRC = join(I18N, "..");
const read = (path: string) => readFileSync(path, "utf8").replace(/\r\n/g, "\n");

function walk(node: unknown, path: string, out: [string, string][]) {
  if (typeof node === "string") out.push([path, node]);
  else if (typeof node === "function") {
    try { walk((node as (...a: unknown[]) => unknown)(1, 2, 3), path, out); } catch { /* 参数形状不符的跳过 */ }
  } else if (Array.isArray(node)) node.forEach((v, i) => walk(v, `${path}[${i}]`, out));
  else if (node && typeof node === "object") for (const [k, v] of Object.entries(node)) walk(v, path ? `${path}.${k}` : k, out);
}
const strings = (dict: unknown) => { const out: [string, string][] = []; walk(dict, "", out); return out; };

/**
 * 跳过从 i 开始的一段「非代码」：注释（含嵌套块注释）、字符串、原始字符串（r"…"、r#"…"#、br#"…"#）、
 * 字符字面量（'{'、'\n'）。i 处不是这些就返回 null。生命周期 'a 不算字符字面量。
 */
function skipRustNonCode(src: string, i: number): number | null {
  const c = src[i];
  const next = src[i + 1];
  if (c === "/" && next === "/") {
    const end = src.indexOf("\n", i);
    return end < 0 ? src.length : end;
  }
  if (c === "/" && next === "*") {
    let depth = 1;
    let k = i + 2;
    while (k < src.length && depth > 0) {
      if (src.startsWith("/*", k)) { depth++; k += 2; } else if (src.startsWith("*/", k)) { depth--; k += 2; } else k++;
    }
    return k;
  }
  // 原始字符串：r 或 br 后跟若干 # 再跟 "；r 前面不能是标识符字符（避免把 `for"` 之类误认）。
  const raw = c === "r" || c === "b" ? /^b?r(#*)"/.exec(src.slice(i, i + 64)) : null;
  if (raw && !/\w/.test(src[i - 1] ?? "")) {
    const close = `"${raw[1]}`;
    const end = src.indexOf(close, i + raw[0].length);
    return end < 0 ? src.length : end + close.length;
  }
  if (c === '"') {
    let k = i + 1;
    while (k < src.length && src[k] !== '"') k += src[k] === "\\" ? 2 : 1;
    return k + 1;
  }
  if (c === "'") {
    if (next === "\\") {
      const end = src.indexOf("'", i + 3);
      return end < 0 ? src.length : end + 1;
    }
    if (src[i + 2] === "'") return i + 3;
    return null; // 生命周期或标签
  }
  return null;
}

/** 从 #[cfg(test)] 之后的位置 k 找到它标注的那一项的结尾（不含）。 */
function cfgTestItemEnd(src: string, k: number): number {
  let depth = 0;
  let angle = 0; // 泛型尖括号（`impl<A, B>`、`fn f<A, B>`）里的逗号不算项结束；`->`、`=>` 的 `>` 不算
  while (k < src.length) {
    const skipped = skipRustNonCode(src, k);
    if (skipped !== null) { k = skipped; continue; }
    const c = src[k];
    if (depth === 0 && c === "<") angle++;
    else if (depth === 0 && c === ">" && src[k - 1] !== "-" && src[k - 1] !== "=") angle = Math.max(0, angle - 1);
    else if (c === "," && depth === 0 && angle === 0) return k + 1; // 枚举变体、结构体字段、不带块的 match 分支
    if (c === "(" || c === "[" || c === "{") depth++;
    else if (c === ")" || c === "]" || c === "}") {
      if (depth === 0) return k; // 碰到外层的右括号：项已经结束（如结构体最后一个字段），不吞外层
      depth--;
      if (c === "}" && depth === 0) {
        // `mod x { … }`、`fn f() { … }`、`impl … { … }` 到此结束；`const C: S = S { … };` 把分号也带上。
        const after = /^\s*;/.exec(src.slice(k + 1));
        return k + 1 + (after ? after[0].length : 0);
      }
    } else if (c === ";" && depth === 0) return k + 1; // `mod x;`、`use …;`、`const …;`
    k++;
  }
  return src.length;
}

/**
 * 去掉 Rust 源码里所有 #[cfg(test)] 标注的项，只留生产代码。被去掉的字符换成空格、换行保留，所以行号与源文件一致。
 *
 * 做法：逐字符扫，跳过注释、字符串、原始字符串和字符字面量；在代码里遇到 #[cfg(test)] 时，从属性往后按
 * ( [ { 配对找项的结尾：先在顶层遇到 `;` 就到分号为止（`mod x;`、`use …;`），先进入 `{` 就到配对的 `}` 为止
 * （`mod x { … }`、`fn`、`impl`）。属性和项之间夹的其他属性、注释一并去掉。文件级 #![cfg(test)] 整份去掉。
 *
 * 局限（够守卫用，不是完整的 Rust 解析器）：
 * - 只认字面的 #[cfg(test)]；#[cfg(all(test, …))]、#[cfg_attr(test, …)] 不算。
 * - 尖括号只在顶层粗略计数（判断逗号）；标在语句上的 `let x = if a { … } else { … };` 会在第一个 `}` 处结束。
 * - 标在枚举变体、结构体字段、match 分支上时到顶层逗号为止；分支守卫在顶层写 `a < b` 比较会扰乱尖括号计数。
 * - 内层模块里的 `#![cfg(test)]`（`mod t { #![cfg(test)] … }`）不认，那个模块照常扫（宁可多扫，不漏扫）。
 * - 字符字面量只认 'x' 和 '\…' 两种写法；宏里自造的奇怪记号不认。
 */
function stripCfgTest(src: string): string {
  // 文件级只认文件开头（跳过空白、注释和其他内部属性）的 #![cfg(test)]。不用 /m 在全文里找：内层模块的
  // `#![cfg(test)]`、或多行字符串里以它开头的一行，都会让整份文件被清空。
  const fileLevel = /^(?:\s+|\/\/[^\n]*|\/\*[\s\S]*?\*\/|#!\[(?!\s*cfg\s*\(\s*test\s*\)\s*\])[^\]]*\])*#!\[\s*cfg\s*\(\s*test\s*\)\s*\]/;
  if (fileLevel.test(src)) return src.replace(/[^\n]/g, " ");
  const attr = /#\[\s*cfg\s*\(\s*test\s*\)\s*\]/y;
  const ranges: [number, number][] = [];
  let i = 0;
  while (i < src.length) {
    const skipped = skipRustNonCode(src, i);
    if (skipped !== null) { i = skipped; continue; }
    attr.lastIndex = i;
    if (src[i] === "#" && attr.test(src)) {
      const end = cfgTestItemEnd(src, attr.lastIndex);
      ranges.push([i, end]);
      i = end;
      continue;
    }
    i++;
  }
  let out = "";
  let last = 0;
  for (const [start, end] of ranges) {
    out += src.slice(last, start) + src.slice(start, end).replace(/[^\n]/g, " ");
    last = end;
  }
  return out + src.slice(last);
}
const words = (lang: "zh" | "en") => Object.values(vocab[lang]).flatMap((group) => Object.values(group));

/** 字典里与词表同字、但说的不是会话 / 请求 / 送达状态的整条字面量（行内容片段 → 理由）。 */
const SAME_WORD_OTHER_MEANING: Record<"zh" | "en", Record<string, string>> = {
  zh: {},
  en: {
    "checkState:": "CI 检查在跑，是代码托管平台的状态，不是会话状态",
    "runGroup:": "设置页分组标题「运行」类设置，不是状态词",
  },
};

/** 被收敛掉的旧说法。键路径白名单只放「说的是另一件事」的，状态词不许进。 */
const BANNED_ZH: [RegExp, string][] = [
  [/出错了/, "出错"],
  [/待审批|等待审批|等待批准/, "待批准"],
  [/已收到/, "已排队"],
  [/进行中/, "运行中"],
  [/子代理/, "子任务"],
  [/已手动终止|已终止/, "已中断"],
  // 做空 ⑫：与「已排队」「运行中」「待批准」并存的近义说法。
  [/排队中/, "已排队"],
  [/正在运行(?:…|\.\.\.|$)/, "运行中"],
  [/不再等待/, "待批准 / 审批请求已结束"],
];
// 不算状态词、所以不在上表里的：「正在运行命令」「正在读取文件」这类过程块标题（chat.turnToolDoing）。它们说的是
// 「此刻在做哪个动作」，带宾语，每类工具一句；会话与调用的状态仍只有「运行中」一个词。
const BANNED_EN: [RegExp, string][] = [
  [/\berrored\b/i, "Error"],
  [/pending approval|awaiting approval|waiting for approval/i, "Needs approval"],
  [/awaiting answer/i, "Needs answer"],
  [/^received$/i, "Queued"],
  [/\bin progress\b/i, "Running"],
  [/\bsubagents?\b/i, "Subtask"],
  [/interrupted by you/i, "Interrupted"],
];
const ALLOWED: Record<string, string> = {
  // 「进行中」在这些键里说的是「未归档的会话」（对照 Kimi 的 进行中 → 已完成），不是运行状态。
  "sticker.unarchive": "未归档的会话",
  "sticker.stripMore": "未归档的会话",
  "admin.statusOpen": "未归档的会话",
  "admin.reopen": "未归档的会话",
  "admin.reopenCount": "未归档的会话",
  "admin.batchReopenedToast": "未归档的会话",
  "chat.sidebarTabOpen": "未归档的会话",
  "chat.sidebarReopenFailed": "未归档的会话",
  "chat.dirGoneNoReopen": "未归档的会话",
  "worktree.reason.shared_session": "未归档的会话",
  // PR 与 CI 检查的状态是代码托管平台的词，不是会话状态。
  "forge.prState.open": "PR 状态",
  "forge.checkState.pending": "CI 检查状态",
  // 扩展清单里的「子代理」是 Claude Code 的自定义 agent 定义（扩展种类），不是对话里派出的子任务。
  "extensions.kinds.agent": "扩展种类",
  "extensions.counts.agent": "扩展种类",
};

function guardedFiles(dir: string, out: string[] = []): string[] {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) {
      // i18n 由前两道检查管；generated 是后端产物；test / demo / poster 是固件与营销物料。
      if (!["i18n", "generated", "test", "demo", "poster"].includes(entry.name)) guardedFiles(path, out);
      continue;
    }
    if (/\.tsx?$/.test(entry.name) && !/\.test\.tsx?$/.test(entry.name) && !/\.harness\.tsx?$/.test(entry.name)) out.push(path);
  }
  return out;
}

describe("状态词表", () => {
  it("中英文键一致，词不超过 20 字、不带破折号和分号", () => {
    const shape = (lang: "zh" | "en") => Object.entries(vocab[lang]).map(([group, entries]) => [group, Object.keys(entries)]);
    expect(shape("en")).toEqual(shape("zh"));
    for (const lang of ["zh", "en"] as const) {
      for (const word of words(lang)) {
        expect(word.length, word).toBeGreaterThan(0);
        expect(word.length, word).toBeLessThanOrEqual(20);
        expect(word).not.toMatch(/[—–；;]/);
      }
    }
  });

  it("同一组里两个状态不共用一个词", () => {
    for (const lang of ["zh", "en"] as const) {
      for (const [group, entries] of Object.entries(vocab[lang])) {
        const list = Object.values(entries);
        expect(new Set(list).size, `${lang}.${group}`).toBe(list.length);
      }
    }
  });

  it("字典挂的就是词表本身", () => {
    expect(zh.vocab).toBe(vocab.zh);
    expect(en.vocab).toBe(vocab.en);
  });

  it.each(["zh", "en"] as const)("%s 字典源码不再把词表的词写成字面量", (lang) => {
    const source = read(join(I18N, `${lang}.ts`));
    const allowed = SAME_WORD_OTHER_MEANING[lang];
    const offences: string[] = [];
    source.split("\n").forEach((line, index) => {
      const code = line.trim();
      if (code.startsWith("//") || code.startsWith("*") || code.startsWith("/*")) return;
      for (const word of new Set(words(lang))) {
        // 作为键（"回合出错": …）不算，只看值位置的整条字面量。
        const literal = new RegExp(`(?<![\\w"])"${word.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}"(?!\\s*:)`);
        if (!literal.test(code)) continue;
        if (Object.keys(allowed).some((fragment) => code.includes(fragment))) continue;
        offences.push(`${lang}.ts:${index + 1} 「${word}」应引用 vocab → ${code.slice(0, 120)}`);
      }
    });
    expect(offences).toEqual([]);
  });

  it("字典成句里没有被收敛掉的旧说法", () => {
    const scan = (dict: unknown, banned: [RegExp, string][]) => strings(dict)
      .filter(([path]) => !path.startsWith("vocab."))
      .flatMap(([path, text]) => banned
        .filter(([re]) => re.test(text) && !ALLOWED[path.replace(/\[\d+\]$/, "")])
        .map(([, use]) => `${path}: 「${text}」应说「${use}」`));
    expect(scan(zh, BANNED_ZH)).toEqual([]);
    expect(scan(en, BANNED_EN)).toEqual([]);
  });

  it("白名单里的键都还在字典里（键没了就该从白名单删掉）", () => {
    const paths = new Set(strings(zh).map(([path]) => path.replace(/\[\d+\]$/, "")));
    expect(Object.keys(ALLOWED).filter((path) => !paths.has(path))).toEqual([]);
  });

  it("渲染代码不硬编码状态词", () => {
    const files = guardedFiles(SRC);
    expect(files.length).toBeGreaterThan(100);
    const zhWords = [...new Set(words("zh"))];
    const offences: string[] = [];
    for (const file of files) {
      read(file).split("\n").forEach((line, index) => {
        const code = line.trim();
        if (code.startsWith("//") || code.startsWith("*") || code.startsWith("/*") || code.startsWith("{/*")) return;
        for (const word of zhWords) {
          if (new RegExp(`["'\`>]${word}["'\`<]`).test(code)) offences.push(`${relative(SRC, file)}:${index + 1} 硬编码「${word}」`);
        }
        for (const [re] of BANNED_ZH) {
          if (new RegExp(`["'\`>](?:${re.source})["'\`<]`).test(code)) offences.push(`${relative(SRC, file)}:${index + 1} 硬编码旧说法 ${re.source}`);
        }
      });
    }
    expect(offences).toEqual([]);
  });

  it("后端插件不把状态词当正文硬编码下发", () => {
    // 状态词由前端按界面语言给：后端下发中文正文，英文界面就会露中文（走查显示 B15）。
    const root = join(SRC, "../src-tauri/crates/meowo-agent/src");
    const files: string[] = [];
    const collect = (dir: string) => {
      for (const entry of readdirSync(dir, { withFileTypes: true })) {
        const path = join(dir, entry.name);
        if (entry.isDirectory()) collect(path);
        // *_tests.rs 是整份的测试模块（回放测试的块标签等），不是下发给界面的正文。
        else if (entry.name.endsWith(".rs") && !entry.name.endsWith("_tests.rs")) files.push(path);
      }
    };
    collect(root);
    expect(files.length).toBeGreaterThan(20);
    const zhWords = [...new Set(words("zh"))];
    const offences: string[] = [];
    for (const file of files) {
      const name = relative(root, file).replace(/\\/g, "/");
      // 测试模块里的断言与样本不是下发给界面的正文；测试模块后面的生产代码照样要扫。
      const production = stripCfgTest(read(file));
      production.split("\n").forEach((line, index) => {
        const code = line.trim();
        if (code.startsWith("//")) return;
        for (const word of zhWords) {
          if (code.includes(`"${word}"`)) offences.push(`${name}:${index + 1} 硬编码「${word}」`);
        }
      });
    }
    expect(offences).toEqual([]);
  });

  it("应用后端（src-tauri/src 及拆出的 meowo-pty、meowo-git）的文案里没有被收敛掉的旧说法", () => {
    // 这里的中文多是给 formatBackendError 映射的错误原因，也有直接上屏的。做空 ⑫ 发现 pty.rs 写着
    // 「Agent 已不再等待审批」，此前只扫 crates/meowo-agent，扫不到它。pty、面板终端、git 工作区后来搬进
    // meowo-pty / meowo-git，宿主原样再导出，一并扫。
    const root = join(SRC, "../src-tauri");
    const files: string[] = [];
    const collect = (dir: string) => {
      for (const entry of readdirSync(dir, { withFileTypes: true })) {
        const path = join(dir, entry.name);
        if (entry.isDirectory()) collect(path);
        // *test(s).rs 是测试模块；*probe.rs 是真机探针（ignored 测试，里面的中文是发给模型的提示词与断言说明，
        // 不上屏）。
        else if (entry.name.endsWith(".rs") && !/(tests?|probe)\.rs$/.test(entry.name)) files.push(path);
      }
    };
    for (const dir of ["src", "crates/meowo-pty/src", "crates/meowo-git/src"]) collect(join(root, dir));
    expect(files.length).toBeGreaterThan(20);
    const offences: string[] = [];
    for (const file of files) {
      const name = relative(root, file).split("\\").join("/");
      const production = stripCfgTest(read(file));
      production.split("\n").forEach((line, index) => {
        const code = line.trim();
        if (code.startsWith("//")) return;
        // 只看字符串字面量里的内容。
        for (const literal of code.match(/"(?:[^"\\]|\\.)*"/g) ?? []) {
          for (const [re, use] of BANNED_ZH) {
            if (re.test(literal.slice(1, -1))) offences.push(`${name}:${index + 1} ${literal} 应说「${use}」`);
          }
        }
      });
    }
    expect(offences).toEqual([]);
  });

  it("后端通知标题的状态词取自同一份词表，不再各写一句", () => {
    const settings = read(join(SRC, "../src-tauri/src/settings.rs"));
    expect(settings).toContain(`include_str!("../../src/i18n/statusVocab.json")`);
    for (const key of ["notify.error", "notify.waiting", "notify.pending.approval", "notify.pending.question", "notify.pending.plan", "notify.pending.gate", "notify.blocked"]) {
      expect(settings, key).not.toMatch(new RegExp(`"${key.replace(/\./g, "\\.")}"\\)\\s*=>\\s*"`));
      expect(settings, key).toMatch(new RegExp(`"${key.replace(/\./g, "\\.")}" => \\("(session|request)", "\\w+"\\)`));
    }
  });
});

describe("stripCfgTest：后端扫描前剔除测试代码", () => {
  const lines = (src: string) => stripCfgTest(src).split("\n").map((line) => line.trim());

  it("中间的测试模块去掉，后面的生产代码保留，行号不变", () => {
    const src = [
      'fn a() { let _ = "生产一"; }',
      "#[cfg(test)]",
      "mod tests {",
      "    #[test]",
      '    fn t() { assert_eq!(x(), "测试"); }',
      "}",
      'fn b() -> &\'static str { "生产二" }',
    ].join("\n");
    expect(lines(src)).toEqual([
      'fn a() { let _ = "生产一"; }', "", "", "", "", "", 'fn b() -> &\'static str { "生产二" }',
    ]);
  });

  it("字符串、原始字符串、字符字面量和注释里的花括号不计数", () => {
    const src = [
      "#[cfg(test)]",
      "mod tests {",
      '    const A: &str = "}}}";',
      '    const B: &str = r#"{ "}" }"#;',
      "    const C: char = '}';",
      "    // }",
      "    /* } /* } */ } */",
      "    fn f<'a>(s: &'a str) -> &'a str { s }",
      "}",
      'const KEEP: &str = "保留";',
    ].join("\n");
    const out = lines(src);
    expect(out.slice(0, 9).every((line) => line === "")).toBe(true);
    expect(out[9]).toBe('const KEEP: &str = "保留";');
  });

  it("#[cfg(test)] mod x; 与单个 use / fn / const 只去掉那一项", () => {
    const src = [
      "#[cfg(test)]",
      "mod account_tests;",
      "#[cfg(test)] use std::collections::HashMap;",
      "#[cfg(test)]",
      "#[allow(dead_code)]",
      "const SAMPLE: [u8; 2] = [1, 2];",
      "#[cfg(test)]",
      'fn helper() -> String { "样本".into() }',
      'pub fn real() -> &\'static str { "生产" }',
    ].join("\n");
    expect(lines(src)).toEqual(["", "", "", "", "", "", "", "", 'pub fn real() -> &\'static str { "生产" }']);
  });

  it("嵌套模块整块去掉，外层模块里测试模块之后的代码保留", () => {
    const src = [
      "mod outer {",
      "    #[cfg(test)]",
      "    mod tests {",
      "        mod inner { fn g() { if true { } } }",
      "    }",
      '    pub fn after() -> &\'static str { "外层生产" }',
      "}",
    ].join("\n");
    expect(lines(src)).toEqual([
      "mod outer {", "", "", "", "", 'pub fn after() -> &\'static str { "外层生产" }', "}",
    ]);
  });

  it("字符串里写着 #[cfg(test)] 不算属性", () => {
    const src = 'const DOC: &str = "#[cfg(test)] mod x { }";\nfn keep() {}';
    expect(stripCfgTest(src)).toBe(src);
  });

  it("枚举变体、不带块的 match 分支到逗号为止，不吞后面的生产分支；泛型里的逗号不算", () => {
    const src = [
      "enum E { #[cfg(test)] A, B }",
      'fn f(x: u8) -> &\'static str { match x { #[cfg(test)] 0 => "测试", _ => "生产" } }',
      "#[cfg(test)]",
      "impl<A, B> T for (A, B) { fn t() {} }",
      'const KEEP: &str = "保留";',
    ].join("\n");
    const out = lines(src);
    expect(out[0]).toMatch(/^enum E \{\s+B \}$/);
    expect(out[1]).toContain('_ => "生产"');
    expect(out[1]).not.toContain('"测试"');
    expect(out[2]).toBe("");
    expect(out[3]).toBe("");
    expect(out[4]).toBe('const KEEP: &str = "保留";');
  });

  it("文件级只认文件开头的 #![cfg(test)]：内层模块的、字符串里的都不会清空整份文件", () => {
    const head = "//! 头注释\n#![allow(dead_code)]\n#![cfg(test)]\nfn t() {}";
    expect(lines(head).every((line) => line === "")).toBe(true);
    const inner = 'mod t {\n    #![cfg(test)]\n}\nfn keep() -> &\'static str { "保留" }';
    expect(stripCfgTest(inner)).toContain('"保留"');
    const raw = 'const S: &str = r"\n#![cfg(test)]\n";\nfn keep() -> &\'static str { "保留" }';
    expect(stripCfgTest(raw)).toContain('"保留"');
  });
});

describe("取词函数", () => {
  it.each([["zh", zh], ["en", en]] as const)("%s：会话六态加已中断都有词，未知状态不露内部标识", (_, t) => {
    for (const tone of ["running", "pending", "waiting", "offline", "ended", "error", "interrupted"]) {
      expect(sessionStatusLabel(t, tone)).toBe((t.vocab.session as Record<string, string>)[tone]);
      expect(sessionStatusLabel(t, tone)).not.toBe("");
    }
    expect(sessionStatusLabel(t, "weird")).toBe("");
    expect(sessionToneLabels(t).on).toBe(t.vocab.session.online);
  });

  it.each([["zh", zh], ["en", en]] as const)("%s：请求种类未知时说待处理，侧栏有审批时说待批准", (_, t) => {
    expect(requestStatusLabel(t, "approval")).toBe(t.vocab.request.approval);
    expect(requestStatusLabel(t, "question")).toBe(t.vocab.request.question);
    expect(requestStatusLabel(t, null)).toBe(t.vocab.request.blocked);
    expect(requestStatusLabel(t, "permission")).toBe(t.vocab.request.blocked);
    expect(sessionRowLabel(t, "running", true)).toBe(t.vocab.request.approval);
    expect(sessionRowLabel(t, "error", false)).toBe(t.vocab.session.error);
  });

  it.each([["zh", zh], ["en", en]] as const)("%s：六个送达状态各有一个词，瞬态 received 不显示", (_, t) => {
    const phases = ["sending", "pending", "accepted", "inserted", "uncertain", "failed"];
    const labels = phases.map((phase) => deliveryStatusLabel(t, phase));
    expect(labels.every(Boolean)).toBe(true);
    expect(new Set(labels).size).toBe(phases.length);
    expect(deliveryStatusLabel(t, "received")).toBe("");
  });
});
