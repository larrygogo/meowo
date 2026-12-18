# AGENTS.md

Meowo — 桌面看板应用，托管多个 AI CLI（claude/kimi/codex/antigravity/opencode）会话。Tauri v2：前端 React/TS（`app/`），Rust 后端（`app/src-tauri/`，workspace 含 `meowo-store` / `meowo-agent` / `meowo-reporter` / `meowo-protocol` / `meowo-git` / `meowo-pty` 六个 crate；git/forge/github/team 与 fsutil/openwith/workspace 在 `meowo-git`，托管终端的 PTY broker（含审批）、屏幕检测 detect、进程表 proc、环境清理 clean_env、对话窗面板终端 shell_terminal 在 `meowo-pty`（宿主能力经 `pty::PtyHost` 注入，实现在宿主 `pty_host.rs`）。命令一般在宿主留 `#[tauri::command]` 薄壳转发；例外是 shell_terminal 的命令随文件在 `meowo-pty` 里，宿主 glob 再导出后照常注册），官网在 `site/`。

## 构建与验证（改动后必跑）

```bash
cd app && bunx tsc --noEmit          # 类型
cd app && bun run test               # vitest 全量（改动大时）；单文件 bunx vitest run <file>
cd app/src-tauri && cargo check
cd app/src-tauri && cargo clippy --workspace --all-targets   # 必须零警告（CI -D warnings）
cd app/src-tauri && cargo test --workspace   # 或按 crate：cargo test -p meowo-store 等
cd app && bun run lint               # oxlint：hooks 规则；any 与 @ts-ignore 零容忍
node scripts/ratchets/run.mjs        # 棘轮：文件行数上限、模糊文件名（helpers/utils/misc）
```

- 棘轮门禁：上线时已有的违规记在 `scripts/ratchets/*-baseline.txt`，**基线只许缩短**。撞上报错按报错里写的改（拆文件、按内容起名），不要往基线里加条目；修好存量后跑 `node scripts/ratchets/run.mjs --prune` 删掉对应条目。
- 新测试要先在没有改动的代码上跑一次、确认它会失败，再提交。只会通过的测试拦不住回归。

- E2E：`cd app && node e2e/run.mjs`——Node 22 或更新（CI 钉 26）。debug 构建共用 `~/.meowo`，本机有会话在跑时别跑，CI 上手动触发 CI workflow 即可跑 e2e。会构建 E2E 专用二进制（`--features e2e`），WDIO 权限文件临时拷入跑完即删。
- worktree 里编 Rust 用它自己的 `target`，不要 `CARGO_TARGET_DIR` 指向主检出或别的检出：cargo 给 workspace 内部 crate 的产物名和指纹只看相对路径、只比修改时间，多个检出共用一个 target 会互相覆盖，另一边就拿到旧版本产物（典型症状：源码里有的函数报 `cannot find function`）。新 worktree 缺 `app/dist`、`app/dist-mobile`、`app/src-tauri/binaries` 时从主检出拷过去。
- 前端契约：`app/src/generated/contracts/` 由 ts-rs 在 `cargo test` 时生成，改了后端 DTO 要跑测试再提交生成物；CI 校验无 diff。
- CLI 漂移检查：`node app/scripts/cli-drift.mjs`（CLI 升级后跑，扫本机已装 CLI 的程序文件，报 Meowo 依赖的文案找到/缺失与规则位置；清单由 `cargo test -p meowo-agent --lib` 从插件规则生成，正则规则的样例在各插件 `cli_text_deps`）。运行时拼接的文案用 `CliTextDep::near` 声明「各段都在且相距 ≤N 字节」，别标不搜、也别只搜一段泛词；transcript/wire/rollout 的事件名、字段用 `CliTextDep::record`（测试要求插件源码里确实在用）；`--version` 首行格式用 `CliTextDep::version_line`（脚本比对真实首行，不在程序文件里搜：链接布局会让间距乱跳）。
- 界面样式：改界面前先读根目录 `DESIGN.md`（Meowo 的配色、字号、圆角、动效取值和项目自己的禁用项）。
- 界面文案：写任何用户看得到的文字前先读 `docs/copy-style.md`（说什么、怎么说、多长、术语表）。
- i18n：`zh.ts` 是基准，`Dict = typeof zh` 编译期对齐——加键 zh/en 必须同步，有 key 集奇偶测试。

## 代码纪律

- **注释用中文、解释「为什么」**（附上实拍/实测出处），不解释「是什么」。
- 最小改动；不翻案 `docs/ux-backlog.md` 等文档里已定论的决策（如托盘角标不采纳、dev 数据共享是用户明确要求）。标了「用户要求/实拍定案」的注释先问再动。
- 弹层统一走 `escLayers` / `useDismissable`；新建自绘弹层必须接入（Esc 误拒审批有前科）。
- 用户向错误文案走 `formatBackendError` + `i18n/errors.ts` 双语映射，后端错误用 `模块/代码` 结构化 reason。
- 状态判定单点：`activityTone`（`app/src/activity.ts`）是看板/侧栏/后端 `tab_class` 的共同地基，别另起炉灶。
- **手机桥参数结构体在 `meowo-protocol/src/bridge.rs`**（deny_unknown_fields；手机端 400 事故出处），ts-rs 生成到 `generated/contracts/bridge/`，`api.ts` 桥接 invoke 一律 `{…} satisfies XxxArgs`，多键少键 tsc 直接报错。改字段后跑 `cargo test -p meowo-protocol` 提交生成物；桥另有样例 payload 测试管 null 与缺键，改样例时同步。

## 平台注意事项

- Windows 是主开发机；`cfg(macos)` 代码本机编译不到，逻辑自查 + 靠 CI（ci.yml 双矩阵）。动 macOS 代码在 PR 里标注「未经本机编译」。
- 吸边/预览窗仅 Windows 实装（`snap*.rs`，Linux 休眠、macOS 面板无吸边）。
- `app/src-tauri` 下跑测试/构建时注意：运行中的 dev 实例会锁 `target/debug/meowo-app.exe`（os error 5 时先停实例）。
- 真机探针在 `app/src-tauri/tests/probe_*.rs`（ignored，spawn 真实 CLI，可复跑）。

## 发版

**先读 `docs/releasing.md`**（版本号规则、正式/试用两条更新通道、试用版的数据回退要求、发后自检）。要点：

1. 写 `docs/release-notes/vX.Y.Z.md`（tag 同名，release.yml 强制，正文自动取自它）。它是给用户看的，照 `docs/release-notes/README.md` 写，用 `node scripts/check-release-notes.mjs <文件>` 自查；测试和验证情况写进 PR 描述，不写进这里。
2. bump `app/src-tauri/Cargo.toml`（版本唯一真源）与 `app/package.json`，`cargo check` 刷新 Cargo.lock。
3. 推 main 等 CI 绿 → Actions 里手动运行 Release workflow（`gh workflow run release.yml --ref <分支>`；正式版必须从 main，试用版可从分支）。它自己打 tag、并行构建 win + macOS(arm64 / x64 两个独立 dmg)、最后合并 latest.json，产 draft release（试用版自动标预发布），点 Publish 后 update-channel.yml 同步试用通道。**别手工推 tag**：tag 引用上的 Rust 缓存谁也读不到，从 main 触发才能复用上次发版的缓存。
4. macOS 真机按 `docs/macos-acceptance-checklist.md` 过一遍。

## 多实例

dev（debug 构建）与安装版共享 `~/.meowo`（数据目录刻意不隔离，用户要求）；dev 有独立 identifier（WebView2 数据/window-state 隔离）且不注册单实例插件——**验证用的 dev 实例用完要收掉**，别留僵尸进程。外库只读聚合（foreign，id+2^40）只在 `MEOWO_DB` 显式指开时激活。
