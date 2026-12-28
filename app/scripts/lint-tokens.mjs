// 设计 token 门禁：扫 src 下的样式表与 ts/tsx 内联样式，拦截已删除的旧档 token。
//
// 为什么要拦：旧档与新档同名不同值（--r-md=6px、--radius-md=8px），引用错了不报错，
// 只会差 2px 或差一档灰度，贴纸、设置、对话窗细节对不齐就是这么来的（UI 调研 sys2）。
// 旧档在 2026-11 统一迁走并删除定义；删除后误引用会静默落到 initial 值（圆角变直角、
// 底色变透明），比差 2px 更难发现，所以在 lint 里直接拦。
//
// 规则只看「引用」和「定义」，注释里提到旧名字不算（历史说明需要能写出来）。
//
// 用法（app/ 下）：bun scripts/lint-tokens.mjs，已接进 `bun run lint`。
import { readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const APP = join(dirname(fileURLToPath(import.meta.url)), "..");
const SRC = join(APP, "src");
const SKIP_DIRS = new Set(["generated", "node_modules"]);
// 覆盖应用主样式表、手机样式表及各功能模块样式表；跳过 demo / poster / inter-subsets。
const APP_CSS = /\.css$/;
const NON_APP_CSS = /(?:[\\/](?:demo|poster)[\\/]|[\\/]inter-subsets\.css$)/;
const isAppCss = (file) => APP_CSS.test(file) && !NON_APP_CSS.test(file);

// 旧档：圆角 --r-*、字号 --fs-*（含 --fs-md 等命名档）、悬停底 --cc-surface* / --cc-selected、阴影 --cc-shadow-*。
// 对照：--fs-9/10→--text-2xs、--fs-11/12→--text-xs、--fs-12-5→--text-sm、--fs-13/md→--text-base、
// --fs-15→--text-lg；--r-sm/md/lg/12/16/pill→--radius-xs/sm/md/lg/xl/full；
// --cc-surface/-hover/--cc-selected→--fill-hover/--fill-selected/--fill-selected-hover；
// --cc-shadow-popup→--shadow-menu、--cc-shadow-panel→--shadow-md。
const OLD = String.raw`--(?:r-[a-z0-9]+|fs-[a-z0-9-]+|cc-surface[a-z0-9-]*|cc-selected|cc-shadow-[a-z]+)(?![\w-])`;
const RULES = [
  { name: "旧档 token 引用", re: new RegExp(String.raw`var\(\s*${OLD}`, "g") },
  { name: "旧档 token 定义", re: new RegExp(String.raw`(?:^|[;{\s])${OLD}\s*:`, "gm") },
  // ts/tsx 里 style.setProperty("--r-md", …) 之类的写法
  { name: "旧档 token 字符串", re: new RegExp(String.raw`["'\`]${OLD}["'\`]`, "g"), only: /\.tsx?$/ },
];

/** 把 CSS 注释换成等长空白（保留换行），行号不变、注释里的旧名字不误报。 */
function stripCssComments(text) {
  return text.replace(/\/\*[\s\S]*?\*\//g, (m) => m.replace(/[^\n]/g, " "));
}

function walk(dir, out) {
  for (const name of readdirSync(dir)) {
    if (SKIP_DIRS.has(name)) continue;
    const p = join(dir, name);
    if (statSync(p).isDirectory()) walk(p, out);
    else if (/\.(css|tsx?)$/.test(name)) out.push(p);
  }
  return out;
}

const problems = [];
for (const file of walk(SRC, [])) {
  const raw = readFileSync(file, "utf8");
  const text = file.endsWith(".css") ? stripCssComments(raw) : raw;
  for (const rule of RULES) {
    if (rule.only && !rule.only.test(file)) continue;
    for (const m of text.matchAll(rule.re)) {
      const line = text.slice(0, m.index).split("\n").length;
      problems.push(`${relative(APP, file).replaceAll("\\", "/")}:${line}  ${rule.name}：${m[0].trim()}`);
    }
  }
  if (isAppCss(file)) problems.push(...checkAppCss(file, raw, text));
}

/**
 * 应用样式表（styles.css / mobile.css）另查四条（UI 调研 sys11 / sys12 / sys14）：
 * - transition 的每一段都要写 --ease-* 缓动：只写时长会落到浏览器默认 ease，同类动效节奏不一。
 * - transition / animation（含 -duration / -delay）的时长与延迟只取 --dur-* / --delay-*（可 calc 乘除；
 *   重设计验收 22）：收敛前同是转圈有 0.7/0.75/0.8/0.9s 四种、同是状态呼吸有 1.2~1.8s 四种。
 *   0 不拦；var() 回退值里的字面时长也拦（回退生效时就是一个没人管的节奏）。
 * - z-index 只取 --z-* 档位（可 calc 加减）：写死数字时谁压谁只能靠全仓搜。
 * - 边框用 var(--hairline)：写死 1px 在高分屏是对话窗细线的两倍粗；确需 1px 的在同一行注明「保留 1px」。
 * 演示页 demo.css、海报 poster.css 不是应用界面，不查。
 */
function checkAppCss(file, raw, text) {
  const out = [];
  const rawLines = raw.split("\n");
  const at = (i) => text.slice(0, i).split("\n").length;
  const name = relative(APP, file).replaceAll("\\", "/");
  for (const m of text.matchAll(/(?<![-\w])transition\s*:\s*([^;}]+)/g)) {
    for (const seg of m[1].split(/,(?![^(]*\))/)) {
      const s = seg.trim();
      if (s === "none" || s === "none !important" || s.includes("var(--ease-")) continue;
      out.push(`${name}:${at(m.index)}  transition 缺缓动 token：${s}`);
    }
  }
  for (const m of text.matchAll(/(?<![-\w])(transition|animation)(?:-duration|-delay)?\s*:\s*([^;}]+)/g)) {
    for (const t of m[2].matchAll(/(?<![\w.-])(\d*\.?\d+)(?:ms|s)\b/g)) {
      if (Number(t[1]) === 0) continue;
      out.push(`${name}:${at(m.index)}  ${m[1]} 时长写死 ${t[0]}：过渡用 --dur-fast/base/slow/slower，循环用 --dur-spin/orbit/pulse/pulse-slow/pulse-fast/indet/bounce/idle，延迟用 --delay-stagger，倍数写 calc(var(--dur-*) * n)`);
    }
  }
  for (const m of text.matchAll(/(?<![-\w])z-index\s*:\s*([^;}]+)/g)) {
    if (!m[1].includes("var(--z-")) out.push(`${name}:${at(m.index)}  z-index 未走 --z-*：${m[1].trim()}`);
  }
  for (const m of text.matchAll(/(?<![-\w])border(?:-top|-right|-bottom|-left)?\s*:\s*1px solid/g)) {
    const line = at(m.index);
    if (!rawLines[line - 1].includes("保留 1px")) out.push(`${name}:${line}  边框写死 1px（用 var(--hairline)，或在同一行注明「保留 1px」的理由）`);
  }
  return out;
}

// 定义了却没人引用的自定义属性（UI 调研 sys17：曾有 14 个）+ 引用了却未定义的自定义属性（曾漏出 --text-md / --fs-md / --cc-font-mono）。
// 引用包括 var(--x) 与 ts/tsx/html 里以字符串出现的 "--x"（setProperty / getPropertyValue / 内联 style）。
{
  const files = walk(SRC, []);
  const htmls = readdirSync(APP).filter((n) => n.endsWith(".html")).map((n) => join(APP, n));
  const codeAndHtml = [...files.filter((f) => !f.endsWith(".css")), ...htmls]
    .map((f) => readFileSync(f, "utf8"))
    .join("\n");
  const all = [...files, ...htmls]
    .map((f) => (f.endsWith(".css") ? stripCssComments(readFileSync(f, "utf8")) : readFileSync(f, "utf8")))
    .join("\n");
  const definedAll = new Set();
  for (const file of files.filter((f) => f.endsWith(".css"))) {
    const text = stripCssComments(readFileSync(file, "utf8"));
    for (const m of text.matchAll(/(?<![\w-])(--[\w-]+)\s*:/g)) definedAll.add(m[1]);
  }
  for (const m of codeAndHtml.matchAll(/["'`](--[\w-]+)["'`]/g)) definedAll.add(m[1]);
  // 运行时计算或带回退值的合法动态属性白名单（不要求在静态 CSS 中声明）。
  const DYNAMIC_ALLOW = new Set(["--app-height"]);
  for (const file of files.filter(isAppCss)) {
    const text = stripCssComments(readFileSync(file, "utf8"));
    const defs = new Set([...text.matchAll(/(?<![\w-])(--[\w-]+)\s*:/g)].map((m) => m[1]));
    for (const d of defs) {
      const esc = d.replace(/[-]/g, "\\-");
      if (new RegExp(`var\\(\\s*${esc}(?![\\w-])`).test(all) || new RegExp(`["'\`]${esc}["'\`]`).test(all)) continue;
      problems.push(`${relative(APP, file).replaceAll("\\", "/")}  定义了未引用的自定义属性：${d}`);
    }
    for (const m of text.matchAll(/var\(\s*(--[\w-]+)(?:\s*,|\s*\))/g)) {
      const token = m[1];
      if (definedAll.has(token) || DYNAMIC_ALLOW.has(token)) continue;
      const line = text.slice(0, m.index).split("\n").length;
      problems.push(`${relative(APP, file).replaceAll("\\", "/")}:${line}  引用了未定义的自定义属性：${token}`);
    }
  }
}

if (problems.length) {
  console.error(problems.join("\n"));
  console.error(`\n设计 token 检查失败：${problems.length} 处。旧档已删除，按本脚本顶部的对照换成 --radius-* / --text-* / --fill-* / --shadow-*；transition/animation 时长、z-index、边框规则见 checkAppCss 注释。`);
  process.exit(1);
}
console.log("设计 token 检查通过");
