# 设计不一致清单（consistency backlog）

> 2026-08-11 全仓深度调研（后端/前端/文档三路）汇总。每条给出位置与建议做法；
> 「状态」列跟踪收敛进度。修一条勾一条，新发现追加，不搞一次性大重写
> （与 [refactor-roadmap.md](refactor-roadmap.md) 同一纪律）。
> 行号为调研时点参考，以实际代码为准。

## P0 —— 行为可疑 / 用户可感知的不一致

| # | 问题 | 位置 | 建议 | 状态 |
|---|---|---|---|---|
| P0-1 | `by_id()` 与 `resolve()` 混用，疑似空 provider 行为分叉 | `chat.rs`、`session_query.rs` 等 | **核实后降级**：store 已在全部读取路径把 NULL/空串归一化为 DEFAULT_PROVIDER（`store.rs:905,1073`、`query.rs:462`，测试 `store.rs:1325` 钉住），分叉在实践中被挡住，非活 bug。分工已写进 `registry.rs::by_id` 文档：前端/设置精确 id 用 by_id，可能来自 DB 的值一律 resolve | 已修（文档化） |
| P0-2 | 确认对话框两套：删除账号（最危险操作）走系统 MessageBox，结束会话走应用主题小窗 `appConfirm`；两处注释互相矛盾 | `AccountSection.tsx:358,757,774,790` vs `confirm.tsx` | 统一到 `appConfirm`，删 plugin-dialog 用法 | 已修（2026-12-08 核对：删除账号在 `ProfileAccounts.tsx` 走 `appConfirm`，设置页无 plugin-dialog 确认；`confirm.tsx` 只在确认窗建不起来时用系统错误框兜底） |
| P0-3 | 首帧占位与真实默认不一致：`menuMode` 首帧 `"context"` 真默认 `"button"`（会闪一次）；`api.ts` 文档写 `session_open_in` 默认 chat，后端实为 terminal（有测试钉住） | `Sticker.tsx:181`、`ChatSidebar.tsx:499`、`api.ts:551-555` vs `settings.rs:37` | 占位改成真默认；订正 api.ts 注释 | 已修（2026-12-08 核对：`ChatSidebar.tsx` 首帧 `menuMode` 为 `"button"`，`Sticker.tsx` 已随会话便签删除；`api.ts` 已写明 `session_open_in` 默认 terminal） |
| P0-4 | README/官网对 opencode 接线说法冲突：官网 DocsContent 称 opencode 走原生 hook，实际是 `~/.config/opencode/plugin/` 桥接插件（README 与代码一致） | `site/components/pages/DocsContent.tsx:126(zh)/:80(en)` | 订正官网文案 | 已修（2026-12-08 核对：官网 DocsContent 中英文都写 opencode 走 `~/.config/opencode/plugin/` 桥接插件） |
| P0-5 | README hook 超时描述错误：写「均 5s」，实际 PermissionRequest 310s（脚本与官网均正确） | `README.md:190`、`README.en.md:191` vs `scripts/install-hooks.mjs:72` | 订正 README | 已修（2026-12-08 核对：README 中英文已不再写 hook 超时，改指官网手动接入说明） |

## P1 —— 架构纪律被绕开

| # | 问题 | 位置 | 建议 | 状态 |
|---|---|---|---|---|
| P1-1 | IPC 契约只有一半走 ts-rs：裸 `Serialize` + 前端手写类型，snake_case 与 protocol 的 camelCase 并存 | 前端 `api.ts` | **首批已修**：`AgentDescriptor`（移入 `meowo_agent::descriptor`，组装下沉插件层）与 `ChatUi` 一族共 18 型就地加 ts-rs 导出（`cargo test -p meowo-agent --lib` 生成，CI 契约步骤已扩）；`SelectorAnchor.kind` 顺手升为真枚举。**刻意保持 snake_case 线格式**——camelCase 统一会波及全部测试夹具，收益不成比例，记录不做。**二批已修**：store 的 `LiveSession`/`Session`/`Todo`/`LiveSessionCounts` 导出（i64 逐字段 `ts(type="number")`，与 protocol 同法），api.ts 仅保留 status/column 等取值收窄与 `LiveItem` app 层增补（后者在宿主 crate，刻意不参与契约导出——契约步骤不编译 tauri 宿主）。剩余：`Settings`（settings.rs，同样受宿主 crate 限制，需评估搬 protocol 或接受手写）、`Account`/`ProviderUsage` 等 | 大部分已修 |
| P1-2 | 手写 `listen()` 样板 15 处、cleanup 三种变体，统一的 `useTauriEvent` 仅 4 个使用点；subscribe-first 模式手抄 6 份 | `App.tsx`、`Sticker.tsx`、`ChatSidebar.tsx`、`ChatWindow.tsx`、`useUpdate.ts`、`ManagedTerminal.tsx` 等 | 迁 `useTauriEvent`；为 settings 抽 `useSettings()` hook | 部分已修（2026-12-08 复核）：组件和 hook 里的手写 listen 迁了 20 处（App 4、useApprovalChannel 3、useUpdate 5、ForgeAccountsSection 2，以及 ChatWindow、useCardLifecycle、useSessionSettings、ForgeBar、SidebarGitBadge、settings/state 各 1）。`useTauriEvent` 加了 `enabled` 参数，保留「不该听时不注册」的条件订阅，并统一兜住非 Tauri 环境的同步抛错。settings 已有 `useSettingsEffect`（8 个消费者），先订阅再拉取的手抄只剩 3 份。**有意保留**：模块级的 `workspaces.ts`、`appearance.ts`；先订阅再拉取、依赖同一 effect 竞态标志的 `useSettings.ts` 本体、`i18n`、`useUpdate` 的 settings 订阅；`ManagedTerminal` 的终端订阅：pty-output/pty-exit 要注册完才拉快照；settings-changed、pty-external-viewers 与 xterm 实例共用同一 effect 的取消标志；重启时的 pty-exit 等待器是命令式的，要 await 注册完再发 stop；`WindowControls` 的窗口作用域 `w.listen`。settings 相关的理由见 hooks/useSettings.ts 文件头 |
| P1-3 | 重复 invoke 未进 api.ts：`rename_session`(3 份)、`set_archived`(4)、`set_session_note`(2)、`open_project_dir`(3)、`open_new_session_window`(5) | Sticker/ChatSidebar/ChatWindow/About | 收编进 api.ts 封装 | 已修：点名的 5 个命令早已各只有 api.ts 一处封装。2026-12-08 又把剩下的跨文件重复收进 api.ts：`open_url`（About、Updater → `openUrl`）、`open_settings`（App、settingsNav → `openSettingsWindow`）、`open_chat_window`（island/openSession → 复用 `openChatWindow`）。剩下直调 invoke 的要么只有一个调用点，要么在专用封装模块里（confirm / windowState / workspaces），要么是只在同一个文件里重复的灵动岛私有命令（App.tsx 的 `island_*`），不属于重复 invoke |
| P1-4 | 工作区新改动：`persist_queued_image` 使插件 crate 直接写宿主临时目录；32MB 上限常量在 agent/app 两 crate 各定义一遍；`$TEMP/meowo-paste` 目录约定两处独立实现 | `plugins/claude/transcript.rs` vs `chat.rs` | 已收敛：`fsutil::paste_root()` + `PASTE_MAX_BYTES` 单点定义，两处消费；crate 文档改为如实描述落盘边界（transcript 解析管线为纯函数共享，落盘不再上提） | 已修 |
| P1-5 | 纯 DB 命令落在 `terminal.rs`（`set_session_launch_selection`/`session_launch_selections`） | `terminal.rs` → `session_command.rs` | 已移入 `session_command.rs`；返回 `HashMap` 暂不立 DTO（纯 string map，无字段可失配），若将来加字段再进 protocol | 已修 |
| P1-6 | 架构守卫覆盖名单滞后（宿主 6 文件、前端 6 文件手工名单） | `lib.rs`、`architecture.test.ts` | 已修：宿主守卫扩至全部 31 个 src 文件（含 macOS——include_str 不参与 cfg 编译；`#[test]` 属性补作跳过触发器修掉深度计数失衡的盲区）；前端改为目录自动枚举 + 文件数下限断言防枚举空转。扩列时实测全部生产代码本就干净——纪律已内化，守卫防回潮 | 已修 |
| P1-7 | 审批详情解析按 pattern id 猜格式（变相身份分支，函数名规避了守卫） | `ChatWindow.tsx`、`terminalAttention.ts` | 已修：`AttentionPattern` 增加 `details` 风格枚举（`proceed_box` 框式 / `arrow_panel` 面板式 / `none`，命名屏幕格式而非 agent），插件声明、前端按声明分发——解析器实现留在前端（过程逻辑无法声明化），**选择**由插件驱动；terminalAttention 的 4 处 id 分支与 ChatWindow 的 3 处（门控/解析器/记住按钮语义）全部改为风格驱动，新 agent 声明相近风格即可复用 | 已修 |
| P1-8 | 终端没有解耦：`pty.rs`（4800 行）里 PTY 与审批 broker 混住，`terminal.rs`（4700 行）直连 `acp`/`profile`/`agent_launch`/`relay` 等十几个宿主模块，终端相关代码合计 1.6 万行全在宿主 crate（2026-12-08 盘点） | `pty.rs`、`terminal.rs`（子模块 `terminal/{focus,account,spawn,chat,restart}.rs`）、`shell_terminal.rs` | 分三步，每步一个 PR：①审批拆成 `pty/approval.rs`（宿主内子模块，只搬不改）；②`pty` + `shell_terminal` 拆成 crate `meowo-pty`，宿主才有的能力（`detect`、`browser_agent`、`lead_native`、窗口）照 meowo-git 用 `host_hooks` 注入；③`terminal.rs` 与 acp/profile/启动流程耦合最深，最后评估，可能留在宿主 | ①已修（#298）；②已修：2a 立 `PtyHost` 接口（#300），2b 把 pty/detect/proc/clean_env 搬进 `meowo-pty`；面板终端 `shell_terminal` 随后也搬进 `meowo-pty`（只搬不改），它对宿主的两处依赖 `shell_claude::prepare`、`terminal::pwsh_available` 改经 `PtyHost`；③已评估：terminal.rs 是会话启动编排，依赖 acp/pty/profile 等十几个宿主模块，不拆 crate，宿主内按职责拆成 terminal/ 子模块 |

## P2 —— 重复实现 / 命名漂移

| # | 问题 | 位置 | 建议 | 状态 |
|---|---|---|---|---|
| P2-1 | agent 身份三种叫法并存：`provider`（DB/DTO/前端）、`agent`（插件层）、`AgentId`（类型），同一文件两词混用 | 全仓 | 约定：持久化字段名保留 `provider`（DB 兼容），代码内新写一律 `agent`；不做批量改名 | 已记录约定 |
| P2-2 | transcript 增量读取两份实现（`read_chat_delta`/`read_transcript_delta`） | `agent/transcript.rs` | 已收敛：`read_chat_delta` 复用 `read_transcript_delta`（`impl AsRef<Path>`），NoChange 不早退以保留空文件首读下发默认模式的行为；`analyze`/`analyze_shared` 本就共用该函数 | 已修 |
| P2-3 | 有界等待子进程逐字重复两处；进程级缓存两种写法；两套手写 LRU | `lib.rs`、`agent/transcript.rs` vs `chat.rs:31-95` | 前两项已收敛：抽 `run_cli_capture(plugin, args, timeout)`，缓存统一 LazyLock。LRU **评估后不合并**：淘汰逻辑仅 5 行同构，但 `ChatMtimes` 的 version 戳还承担并发提交校验（put_if_current），跨 crate 抽象收益小于间接成本 | 已修（LRU 记录不做） |
| P2-4 | `ToolCall` vs `ToolUse` 两套叫法（领域事件 vs IPC），映射函数纯改名 | `agent/transcript.rs:126-153` | 保留双层（边界适配是刻意的），但字段名对齐一种 | 已记录（保留双层） |
| P2-5 | 遗留品牌：备份后缀 `.cckb-bak`、测试临时目录前缀 `cckb-*`；plans 目录 6 份带 `cc-kanban-planN-` 中缀 | `meowo-agent/src/wiring.rs`（`backup_once`） | 已修：写前备份改写 `<文件名>.meowo-bak`；`wiring::existing_backup` 先认新后缀再认旧 `.cckb-bak`，老用户已有的旧备份仍算「已备份」——不改名、不删除、不另起新备份（单测覆盖新旧两种）；share_sync 的备份识别本就按 `bak` 段匹配，两种都认；界面文案改指 `.meowo-bak` 并注明旧名。测试临时目录前缀此前已全部是 `meowo-*`。archive 下 6 份 plans 与 2 份 specs 去掉 `cc-kanban-` 中缀（无按文件名的引用）。**刻意保留**的 cc-kanban 字样：`~/.cc-kanban` 数据目录迁移、旧 statusline 包装脚本识别、macOS 旧 bundle/plist 改名、NSIS 卸旧版——都是识别用户盘上旧品牌遗留物的兼容代码；归档文档与历史发版说明原文不改 | 已修 |
| P2-6 | 行内编辑器两份；roving 键盘导航两份；点外关闭两种策略；board-changed 节流两份 | `ChatSidebar.tsx` vs `Sticker.tsx`；`menu.tsx` vs `widgets.tsx`/`CardContextMenu.tsx` | 节流已收敛（`hooks/useBoardRefresh.ts`）。行内编辑器**评估后不合并**：失焦提交与 ✓/✕ 按钮是刻意不同的交互（各自注释写明理由），共享实质仅 3 行草稿状态 + 已共用的 `editorKeyDown`，合并是形式统一、实质加间接层。roving/点外关闭待收敛 | 已修（2026-12-09）：菜单 roving 四份拷贝（下拉菜单、卡片右键、终端右键、路径菜单）抽成 `menu.tsx` 的 `moveMenuFocus`；设置页三处单选组键盘导航合成 `widgets.tsx` 的 `radioGroupKeyDown`；`pathMenu` 手写点外关闭改用 `useDismissable`。语义不同的不收：RelayAccess（冒泡 mousedown、看两个容器、失焦也关且关前提交输入）；DockWork（选择器判定多个挂 body 的容器、Esc 在 window 捕获段且让位大图）；Tooltip（任意按下都收起，不是点外关闭）；ForgeAccountsSection 平台单选组（无 Home/End、不处理 Enter/空格）；QuestionPanels 页签与侧栏会话列表（到头循环，共用实现到头停）；SidePanel 页签（Alt+←→ 挪位）；GitDiffView 行评论「+」（只有 ↑↓ 且到头停）；切换器、斜杠菜单、@ 补全、模型选择框（焦点留在输入框，只移高亮）；IslandPanel（跨页列表，翻页后延迟聚焦）。统一这些就是改键位或关闭时机，需另行决定。行内编辑器维持不合并 |
| P2-7 | 图标：`sticker/icons.tsx` 图标库与 ~30 处内联 SVG 并存；无 Button 组件，按钮类名 5 套族群 | 见前端调研 | 首批已收敛：`ChevronDownIcon` 新增、`CheckIcon` 参数化（size/strokeWidth/className），down-chevron ×3 与 check ×3 的拷贝全部替换（粗细 2.4/2.5 统一为 2.4）。其余内联 SVG 与 Button 组件抽取待视觉验证轮 | 部分已修 |
| P2-8 | 「置顶」语义两个（会话星标与窗口置顶）中英文均共用词（zh「置顶」、en「Unpin」撞车） | `zh.ts`、`en.ts` | 曾改「星标置顶/取消星标」区分；2026-08 按用户要求简化回 pin 语义（zh「置顶/取消置顶」、en「Pin to top/Unpin」）——与窗口置顶不同菜单不同层级，实际不混淆，**勿再按本行旧结论改回**。存储键/变量名保持（改键丢用户数据） | 已修（简化回 pin） |
| P2-9 | 注释语言：4 个模块英文头，全仓其余中文；api.ts 混用 `///` 与 `/** */` | 各文件头 | 已修：4 个文件头译为中文、api.ts 注释风格统一。`chat.rs`/`session_query.rs` 内部尚有零星英文 doc（`ChatMtimes` 等），顺手清即可 | 已修（2026-12-09 清完 `chat.rs`/`session_query.rs` 残留英文 doc） |
| P2-10 | CSS：`.chat-compose button` 全局 accent 皮致 8 处「解毒」规则；白色叠层 7 种 alpha 裸值；`.chip` 不吃主题变量；flat 主题逐条覆盖而非 token | `styles.css` | 皮已中性化：核实受益者为零（全部按钮自带完整样式）后基座只留 flex/cursor/禁用态，新按钮不再被染色；解毒规则同值保留（冗余，视觉验证轮可清）。`.h1`/`.chip` 确认被 poster.css 全量覆盖后删除。叠层 token 与 flat 主题 token 化待做 | 已修（2026-12-09）：白色叠层 42 处裸值收成 20 档 `--white-NN` token（取值逐字不变，相近档未合并）；解毒规则核实大多仍在覆盖按钮默认样式，只删 6 处 `height:auto`（及一处 `width:auto`）与两条死规则；扁平风唯一活的覆盖 `.cstrip` 改 token。计算值 259 万项与 209 张截图零差异。剩余：`.tabseg`/`.tabseg-slider`/`.stab`/`.run-mask` 在 TSX 中已无使用，基础样式与主题覆盖都是死样式，待单独清理 |
| P2-11 | Tooltip 与原生 `title` 混用（同一侧栏条目两种气泡） | `ChatSidebar.tsx`、`ChatWindow.tsx` | 已修：5 处换 `data-tip`（TooltipLayer 全窗口挂载，核实过）；`.dd-menu` 内的 2 处**刻意保留**原生 title——TooltipLayer 对菜单区域静默（自绘提示会糊在菜单上），已加注释 | 已修 |
| P2-12 | i18n 7 个 `as Record<string,string>` 逃逸区绕过编译期 key 检查，漏翻静默降级为 id | `zh.ts:130-479`、`en.ts` 对应 | 运行时比对已覆盖 key 对齐；给逃逸区补一条「消费处 fallback 必须可读」的约定即可，不强改类型 | 已记录约定 |
| P2-13 | `getOverview`/`getProjectTasks` 全链路死代码；`Todo` 同名异形；`getLiveSessionsPage` 兼容分支无删除时机 | `api.ts`、`session_query.rs`、`store/query.rs` | 死代码已删（前端 api + 两条 Tauri 命令 + store 的 `overview`/`project_tasks`/`ProjectOverview`/`TaskCard` + 7 个测试）；`Todo` 现由 ts-rs 生成、与 protocol 的 `TodoDto`（hook 输入形）各司其职；兼容分支仍待标注 | 大部分已修：兼容分支已写明用途与删除条件（2026-12-09）——真实后端只返回分页形态，裸数组分支只服务约 60 处测试/演示 mock；改完 mock 即可删，对用户无影响 |
| P2-14 | 插件间模式漂移：Relay 结构体可见性与位置不一（F1）；`launch_options` 变体门控只有 kimi 做（F2）；`HookEvent.timeout` 字段承载秒/毫秒两种单位（F5）；事件白名单只有 kimi/antigravity 有（F6）；`attachment_mention` 三家逐字重复（F7）；登出策略三分但宿主侧删凭据是同一段隐式逻辑（F9）；`login` 的 `Some(&[])` 隐式表示裸启动（F10）；绊线测试只断言部分 agent（F11）；impl 块方法顺序各异（F12） | `plugins/*/mod.rs` | 定一份「插件排版与惯例」清单写进 plugins/mod.rs rustdoc，新改动照做，存量顺手改 | 大部分已修（2026-12-08）：清单已写进 `plugins/mod.rs`。F1 opencode 中转类型改私有并挪到 `PROXY` 后；F7 四家（不是三家）抽成 `mention_when_version_known`；F9 登出判定收成 `Installation::logout_plan`，宿主与能力描述共用；F10 `login` 改为 `LoginEntry::{Subcommand, BareLaunch}`；F11 中转、遥测、代理三处只测部分 agent 的测试改为对深度档全表比对。kimi TOML 写入原先固定写 timeout=5、不读声明值，2026-12-09 改为跟声明走（迁移规则与 JSON 路径相同）。F2、F6 核实是只有那几家需要（kimi 才有两个变体；kimi/antigravity 上游对未知事件名会失效），清单写明何时需要。都不改行为。剩余：F5 只把单位规则写进文档，并加测试钉住各家写出的 timeout 值，没做类型化（单位属于 CLI 配置格式，codex 信任哈希原样包含此值）；F12 存量 impl 方法顺序不重排（上千行搬动无法审），只给新代码定规则 |
| P2-15 | 通知指纹四套并行函数靠"让位"约定串联；`pending_review` 三来源靠 `pending_review_live` 校正；存活判定三处口径靠注释宣称一致 | `watch.rs`、`chat.rs:163-182`、`session_query.rs` | 各写一个单点函数供三处调用（roadmap 阶段 3/4 的延续） | 已修：`session_query::live_view` 出在线判定、存活校正后的 `pending_review`、确认后的屏幕状态，对话页、角标、本库/外库列表、通知循环都经它（`tab_class` 吃它的结果）；看板/角标/通知的审批事实改用排除挂起提问的 `pending_approval_session_ids`，与对话页同一判据。`watch::attention` 把让位阶梯（错误 > 待审批 > 屏幕阻塞 > 等待）收成一处，三个指纹函数删除，四份发送合成 `deliver_attention`，去重表按种类统一推进（首轮播种、被看着时不记指纹挂在种类上）。顺带修三处与看板不一致：等待让位给屏幕阻塞（不再同轮双弹）；托盘计数改用 `tab_class`（后台在跑、屏幕确认 working 算运行中）；通知准入改用 `live_view` 的 connected（托管 PTY 在、pid 未认领的会话不再静默）。后续对齐通知与看板：status=waiting 但屏幕确认 working 时 `attention` 不再发「等待你回复」（看板/托盘算运行中）；只剩后台命令在跑时看板算运行中、通知仍发等待，是 #263 定的有意差异（后台命令可能是常驻 dev server，不能一直压住提醒），已在 `attention` 与 `tab_class` 文档注明并由测试钉住 |
| P2-16 | 状态词守卫（`app/src/i18n/statusVocab.test.ts`）扫后端 `.rs` 时只取文件里第一个 `#[cfg(test)]` 之前的部分，测试模块后面的生产代码扫不到（terminal 拆分时 `terminal.rs` 一句「已终止」因此才暴露；`terminal/account.rs`、`terminal/chat.rs` 等测试模块在中间的文件仍有盲区） | `statusVocab.test.ts` 两个后端扫描用例 | 改为剔除 `#[cfg(test)] mod … { … }` 块（按花括号配对）而不是截断到第一个 `#[cfg(test)]` | 已修：守卫里新增 `stripCfgTest`，跳过注释、字符串、原始字符串、字符字面量后按括号配对去掉每个 `#[cfg(test)]` 标注的项（`mod x { … }`、`mod x;`、单个 `use` / `fn` / `const`、语句块），去掉的部分换成空白、行号不变；附单测。多扫到 29 个文件约 2 万行生产代码，没有新违规。meowo-reporter 不纳入：评估过 6 处命中（`lead.rs` 的「进行中的任务」、`lead_provider.rs`/`lead_waiter.rs`/`team_guard.rs` 的「子代理」等），全是 hook 回给模型的提示与拒绝理由，不上屏，用的是模型侧的说法 |

## P3 —— 文档与代码偏差（详见 docs 治理）

| # | 问题 | 状态 |
|---|---|---|
| P3-1 | `agent-plugin.md` 能力槽清单停在 5 槽（实际 14+），`FsPort` 前后自相矛盾 | 已修 |
| P3-2 | `refactor-roadmap.md` 进度停在 2026-07-19 | 已修 |
| P3-3 | `2026-07-03-chat-window-design.md` 描述与实现相反且无标注 | 已修（归档+横幅） |
| P3-4 | README 遗漏对话窗/新建会话/多账号/屏幕检测等功能；crates 列表缺 2 个；resume 描述 claude-only；技术栈/CI 描述过时 | 已修 |
| P3-5 | `site/README.md` 结构章节列了不存在的组件 | 已修 |
| P3-6 | 49 份历史 specs/plans 与 2 份 0.1.x release notes 混在活文档里 | 已修（归档） |

## 刻意不做（与 roadmap「不做」对齐）

- 不引入 Redux/Zustand；不给 store 加转发层；不重写 `AgentPlugin` 能力槽本体。
- 不为统一命名而批量改 DB 列/持久化字段（`provider` 列、`meowo-starred` 键保持原样）。
- `TranscriptEvent`→`ChatItem` 双层保留：边界适配是刻意设计，虽当前只有一个消费者。
- `config.rs` 不为缩短文件而机械拆分。
