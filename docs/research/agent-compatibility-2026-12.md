# 喵呜跨 Agent 功能一致性审计

2026-12-18 · Windows · 对话、终端、手机桥

## 12 月 18 日改造复测

下文的审计数据保留改动前的结果。本节记录当前工作区源码的变化，尚未打包发布。

| 功能 | 改动与复测 | 适用范围 |
| --- | --- | --- |
| 子任务 | Kimi 的 `Agent`、`AgentSwarm` 和 OpenCode 的 `task` 现在都进入任务栏。打开后按父会话读取分支，后到的线程可以补上。旧日志按调用 ID 尝试找回。 | 找不到归属时不显示其他会话的过程。Kimi 多分支缺少记录时保留未知状态。 |
| 后台命令 | Codex 按终端交互或回合结束后核对到的进程判定。Kimi 按主线程明确标为分离运行的任务判定。完成、失败和宿主关闭后撤销运行标记。 | 这两项针对喵呜对话模式。终端历史和普通长命令缺少可靠信号时不显示。Claude Code 继续使用自身的任务清单。 |
| 后台子任务 | Kimi 单个后台 Agent 在启动回执之后继续运行，收到任务结局才结束。看板、托盘、对话页读取同一份当前计数。 | 一条分支的结局不能代表整个 AgentSwarm。重启宿主后不根据陈旧记录推断任务仍在运行。 |
| Lead | 设置区分 Claude Code 开关和其他 Agent 的账号，提示触发方法。Codex 主线程写入任务文件成功后可以认领未归属任务。 | 已有归属不变。旧任务不会批量补认领。答复后按会话模式显示真实送达状态，不能续跑时提示回原会话继续。 |
| 团队与后台会话 | 团队分工和 FleetView 继续使用 Claude Code 的原生能力。 | 其他 Agent 接入前仍需验证成员发现、消息投递、进程控制和重开恢复。普通子任务面板不能承担这些操作。 |

复测还覆盖了两个容易漏掉的场景。超过 200 条记录的长会话重新打开时，仍在运行的后台命令单独补到任务栏，不改变正文翻页位置。OpenCode 复用同一子会话时，分别核对调用、父子归属和执行时间。无法区分执行区间时仅保留能确认的状态。

### 如何验收

1. 在设置的通用页找到 Lead 工作流。核对当前账号的安装状态，再到对应会话明确要求「用 Lead 做一个任务」。任务创建并归属后，面板应出现在该会话。
2. 在 Kimi 或 OpenCode 对话里派发可查看的子任务。检查任务列表、展开后的步骤、失败和结束状态。回到另一条会话时不应看到这项任务。
3. 在 Codex 或 Kimi 对话里分别跑一条普通命令和一条明确交给后台的命令。只在后台命令运行时查看底栏和会话列表。等命令结束，检查数量归零。手机与桌面应显示一致的数量。

### 回归与边界

- Windows 环境，真实 CLI 搭配本地模拟模型。Codex 0.179.0 核对普通命令、跨回合、回合中断后进程继续和退出。Kimi 2.10.1 核对后台命令成功与失败、后台 Agent、终端空闲答复、运行中答复和离线保存。OpenCode 1.19.6 核对原生 task 调用子线程 read 的运行与完成快照。
- 23 组事件经过 Rust 适配器和前端 `journalDockFacts` 复测，包括 Claude Code、Antigravity 和通用 ACP 对照。注册表覆盖 43 个插件。桌面和手机尺寸页面使用本地演示数据，未连接实体手机，未调用付费模型。没有为 Grok、Qwen Code 等缺乏同类事件的协议增加虚拟入口。
- 在 `app/src-tauri` 下运行 `cargo test --locked -p meowo-app --lib -- acp::parity_tests live_commands_follow acp::codex_journal lead_conversation::`。安装 OpenCode 的机器还可运行 `cargo test --locked -p meowo-agent --lib probe_opencode_task -- --ignored --nocapture`，该探针在独立目录使用本地模拟模型。

## 修改前的审计记录

## 先修什么

1. **先让子任务出现在面板里。** Kimi 的 `Agent` 和 `AgentSwarm`、OpenCode 的 `task` 在对话模式里会被归为普通工具。即使日志有子任务 ID，面板依然是 0 条。Kimi 在终端模式有独立的解析器，切换模式就可能看到不同结果。
2. **再让用户知道 Lead 为什么没有出现。** 现有面板依赖会话能读到的任务。安装、开始工作流、认领任务、答复关卡和继续执行分别有自己的条件。建议优先在会话菜单解释当前账号、当前模式和任务状态。
3. **逐个验证后台命令的开始和结束事件。** 目前只有 Claude Code 的对话适配器能明确把后台命令交给任务栏。长命令、后台子任务和独立后台会话需要分别判断。将所有耗时命令放进后台会误报，也可能让用户误以为可以关闭会话。
4. **保留各家的优势。** 对话模式下 Codex、Kimi 和 OpenCode 有撤回上一轮，Kimi 还有原位继续和接管。以用户能否完成操作为比较标准。

本次只做审计，未改产品行为。优先级是建议。

## 范围与证据

源码基线为 `47c532ea` 的工作区，包含审计开始前的未提交改动。工作区版本 0.9.5，安装版标识 0.9.6。另与本地 `release/v0.9.6` 的 `222c681a` 比对。下文的对话适配器能力表、五条日志转换路径、时间线、Lead 安装与目录授权入口、任务栏和面板判定文件与该发布分支一致。其他文件有差异，未验证二进制与分支逐字节一致。

- **声明** 表示读取插件注册表或适配器能力。还要满足版本、模式、权限、账号与会话条件。
- **回放** 表示把构造的协议事件交给实际 Rust 日志转换器、时间线和前端 `journalDockFacts`。能测出任务栏收到几条记录。没有启动模型，也没有模拟用户点击。
- **终端实测** 使用真实 CLI、临时账号目录、独立数据库和本地模拟模型。验证指定步骤，无法据此断言真实模型一定会主动选择 Lead。
- **待验证** 表示需要补真实输入或实机检查。表中“无”仅指喵呜对应路径无实现或未声明。

注册表共 43 项。7 项有独立插件，其中 Grok 和 Qwen Code 主要接了对话模式。其余 36 项为基础接入，均未声明结构化对话、后台会话管理或原生 Lead 安装。基础接入仍可从终端使用，个别插件另有状态规则。依据为 `crates/meowo-agent/src/registry.rs` 中的 `DEEP`、`ALL`、`CHAT_ONLY_DEEP` 和 `catalog::BASIC`。下文 Rust 路径相对 `app/src-tauri/`，前端路径相对 `app/src/`。

## 对话模式

### 任务、子任务与 Lead

| 操作 | Claude Code | Codex | Kimi | OpenCode | Antigravity | Grok | Qwen Code |
|---|---|---|---|---|---|---|---|
| 结构化对话 | stream-json | app-server | KAP | HTTP/SSE | ACP | ACP | ACP |
| 普通命令归类 | 有 | 有 | 有 | 有 | 按事件 | 按事件 | 按事件 |
| 后台命令单独列出 | 回放通过 | 无标记 | 无标记 | 无标记 | 仅标子任务 | 无标记 | 无标记 |
| 子任务进入任务栏 | 有 | 回放通过 | 漏分类 | 漏分类 | 回放通过 | 依赖事件 | 依赖事件 |
| 子任务过程读取 | 按调用 | 按线程 | 定位有缺口 | 缺读取器 | 按调用或线程 | 缺读取器 | 缺读取器 |
| 子任务专属用量读取 | 有 | 无 | 无 | 无 | 有 | 无 | 无 |
| Lead 安装入口 | 单独开关 | 按账号 | 按账号 | 按账号 | 默认目录 | 无 | 无 |
| 团队工作流安装 | 有 | 无 | 无 | 无 | 无 | 无 | 无 |

“子任务专属用量”只看探测时的 `stream_tokens`，不代表主会话用量或工具回执里没有数字。“依赖事件”表示通用 ACP 接收 `kind=agent` 可以入栏，未取得这家 CLI 的对应实机样本。Lead 行仅列安装方式，面板可见性和自动继续另见下文。

### 其他可见差异

| 操作 | Claude Code | Codex | Kimi | OpenCode | Antigravity、Grok、Qwen Code |
|---|---|---|---|---|---|
| 回合中发消息 | 直接接收 | 直接接收 | 直接接收 | 直接接收 | 喵呜排队 |
| 原生多模态附件 | 有 | 有 | 有 | 有 | 未声明，按路径等方式传递 |
| 对话分叉 | 有 | 有 | 有 | 有 | 看会话协商结果 |
| 撤回上一轮 | 无 | 有 | 有 | 有 | 无 |
| 中断后原位继续上一轮 | 无 | 无 | 有 | 无 | 无 |
| 接管已占用对话 | 无 | 无 | 有 | 无 | 无 |
| 提问通道声明 | 有 | 有 | 有 | 有 | 有 |

能力取自 `src/acp/adapter.rs` 各自的 `capabilities()` 与插件 `broker_question()`。这里的“原位继续”指对话协议提供的上一轮继续操作，与 Lead 答复送达、重开旧会话是三种操作。附件仍受文件类型与模型能力影响。审批在对话模式走协议请求卡，不能由终端审批开关推断。

## 终端模式

下表只比较具体的喵呜接入点。终端里仍可手动使用 CLI 自身的命令。

| 接入点 | Claude Code | Codex | Kimi | OpenCode | Antigravity | Grok | Qwen Code |
|---|---|---|---|---|---|---|---|
| Agent 自行派生的后台会话 | FleetView | 无 | 无 | 无 | 无 | 无 | 无 |
| 主回合结束后核对后台清单 | 有 | 无 | 无 | 无 | 无 | 无 | 无 |
| 子任务记录读取器 | 有 | 有 | 有 | 无 | 有 | 无 | 无 |
| 终端状态识别规则 | 有 | 有 | 有 | 有 | 有 | 无 | 无 |
| 会话分叉声明 | 有 | 有 | 有 | 有 | 无 | 无 | 无 |
| 快照或增量待办工具声明 | 有 | 无 | 有 | 无 | 无 | 无 | 无 |
| 普通审批由喵呜代答的声明 | 有 | 有 | 无 | 无 | 无 | 无 | 无 |
| 终端启动时挂接 MCP | 有 | 有 | 有 | 有 | 有 | 无 | 无 |
| 独立登录账号目录 | 有 | 有 | 有 | 有 | 无 | 无 | 无 |
| 跨账号搬移会话 | 有 | 有 | 有 | 无 | 无 | 无 | 无 |
| 中转配置 | 有 | 有 | 有 | 有 | 有 | 无 | 无 |
| 上下文占用声明 | 有 | 有 | 有 | 无 | 有 | 无 | 有 |
| 主会话用量上报声明 | 有 | 有 | 有 | 无 | 有 | 无 | 无 |

证据来自插件的 `runtime`、`subagents`、`screen_rules`、`fork_mode`、`todo_*_tools`、`broker_approval`、`mcp_attach`、`profile`、`cross_account_session`、`relay`、`provides_context`、`reports_token_usage`。后台清单另查 `plugins/claude/telemetry.rs` 的 `stop_background_inventory`。Antigravity 有 API 账号和中转，独立登录目录一栏不包括 API 账号。待办工具一栏也不包括 Codex 的 `update_plan` 计划。

## 复现与原因

### 1. 子任务 ID 到了，入口仍不出现

`views/chatsession/journalSteps.ts` 的 `journalToolStep` 仅在 `toolKind === "agent"` 时设置委派信息。`journalFacts.ts` 据此构建子任务列表，`views/chat/DockWork.tsx` 在列表非空时展示入口。

| 回放样本 | 工具类别 | 子任务定位 | 后台命令数 | 子任务数 |
|---|---|---|---:|---:|
| Claude Code 返回后台任务 ID | run | 无 | 1 | 0 |
| 同一命令完成通知 | run | 无 | 0 | 0 |
| Codex 普通命令开始 | run | 无 | 0 | 0 |
| Codex 子线程开始、结束 | agent | 有 | 0 | 各 1，运行中转完成 |
| Kimi Agent、AgentSwarm 启动 | other | 无 | 0 | 各 0 |
| Kimi 两种调用带 agent_refs 结束 | other | 有 | 0 | 各 0 |
| Kimi 普通 Shell | run | 无 | 0 | 0 |
| OpenCode task 带 metadata.sessionId | other | 有 | 0 | 0 |
| Antigravity 启动及异步返回 | agent | 有 | 0 | 各 1，仍在运行 |
| 通用 ACP 的 kind=agent / other | agent / other | 有 / 无 | 0 | 1 / 0 |

共 15 个状态样本。每条样本单独送入面板，假设会话在线、主回合仍运行。这里没有验证历史分页、重连或列表去重。普通命令是对照组，未出现后台入口是预期行为。

- **Kimi** 的 `src/acp/kap/journal.rs` 在 `merge_tool_fields` 读取 `agent_refs`，但 `tool_kind_for` 没把两种委派映射为 Agent。终端侧 `plugins/kimi/telemetry.rs` 已能识别。还有第二处缺口，`src/chat.rs` 的详情与实时探测在有线程 ID 时选择线程读取器。Kimi 实现了按调用读取，按线程仍走默认空结果。仅改分类仍可能打不开详情。
- **OpenCode** 的 `src/acp/opencode/journal.rs` 在 `parse_tool_part` 记录会话 ID，分类表却遗漏 `task`。终端侧 `plugins/opencode/telemetry.rs` 能识别名字，但没有子任务读取器。两端都需要检查详情入口。
- **Codex** 在 `src/acp/codex_journal.rs` 兼容 `collabAgentToolCall` 和 `subAgentActivity`。**Antigravity** 在 `acp_dialect.rs` 和 `acp_journal.rs` 中将快速返回的 `invoke_subagent` 标为异步。两者都是正向样本。
- **详情和进度** 共用 `crates/meowo-agent/src/transcript.rs` 的 `read_subagent_threads`、`probe_subagent_threads` 和 `probe_streams`。回放只断言面板列表，未逐家验证侧栏内容。

### 2. 后台命令、后台子任务和独立会话

| 用户看到的现象 | 喵呜需要的信息 | 当前边界 |
|---|---|---|
| 主回合结束，命令仍在运行 | 命令身份、转入后台、退出状态 | Claude Code 对话模式已能配对。其余适配器没有同等标记路径 |
| 派出去的子任务还在工作 | 委派、子线程、运行和完成事件 | Antigravity 已能跨回合保留。Kimi、OpenCode 的分类问题见上 |
| Agent 自己派生一个可独立收消息的会话 | 父子关系、会话端点、可用性 | 只有 Claude Code 插件实现 `runtime()`，见 `plugins/claude/fleet.rs` |

Claude Code 对话模式在 `src/acp/claude_journal.rs` 识别 `backgroundTaskId`，在 `task_notification` 到达或进程退出后收尾。终端侧 `plugins/claude/transcript.rs` 解析启动回执，`src/bg_inventory.rs` 用结束时的清单校正状态。命令完成后对话任务栏会撤去入口，终端清单可保留已结束项目。这也是同一 Agent 两种模式下的差异。

Codex 的 `commandExecution`、Kimi 的 `ToolSnap::body`、OpenCode 的 `parse_tool_part` 都能交付普通命令，后台字段为 false。ACP 这条路径仅为特定异步子任务设置后台字段。终端侧 `views/chat/shared.ts` 的 `isBackgroundShell` 看命令类别和关联结果，PowerShell 也可能命中。改名为“后台命令”可减少误解，仍需补齐事件关联。

现有代码不能证明其他 CLI 完全没有后台能力。优先采集 Kimi 命令完成通知，以及 Codex 命令开始、继续读取和退出三者的关联样本。必须证明命令仍归当前会话所有。没有可靠结束事件时，保留普通命令展示。

### 3. Lead 从安装到继续执行

| 步骤 | 实现和可能断点 | 怎么判断 |
|---|---|---|
| 安装 | Claude Code 有独立开关，其余四家由各插件声明，支持独立目录的还要看具体账号 | 桌面设置 → 通用 → Lead 工作流 → 其他 Agent 的 Lead。默认目录与独立账号分开核对 |
| 开始 | 普通问答不会强制进入 Lead | 明确要求使用 Lead 处理一个实施任务，检查是否真的创建了任务 |
| 归属 | `snapshot_for` 优先查当前会话未完成的任务，再看项目当前任务 | 已认领任务只对属主可见。未认领任务只有在早期阶段允许同项目会话查看 |
| 显示 | `DockWork` 收到任务才显示 Lead 入口 | `lead_task_snapshot` 为空时入口隐藏。更换账号或会话后不能仅凭设置已安装判断 |
| 继续 | 关卡先写入答复，再按会话归属投递 | 已保存、已排队、已接收、已消费是不同阶段。复查同一会话有没有继续执行 |

`src/lead_runtime.rs` 中托管终端的 `dir_grant` 会在启用时纳入 Lead 目录。对话宿主的 `workspace_grant` 只处理工作区目录，KAP 另走会话创建流程。受限写入环境下应实测新任务能否创建和认领。不能由此认定所有对话都写入失败。

`src/lead_conversation.rs` 按任务属主调用 `lead_native`。Codex 和 OpenCode 使用各自的服务队列，Kimi 和 Antigravity 使用会话中的等待器，Claude Code 另有钩子路径。设置中的“答复后自动继续”主要由安装检查和版本条件决定。该状态没有逐一验证当前对话的服务连接、等待器或最后一次消费。

关键代码为 `src/lead.rs`、`src/lead_native/mod.rs`、`crates/meowo-reporter/src/lead.rs`、`views/About.tsx`、`views/chat/LeadPanel.tsx`。团队工作流的安装目录和依赖检查仍在 `src/team.rs`，与多个 Agent 可以使用的 Lead 是两项功能。

### 4. 手机端

`mobile/RemoteApp.tsx` 复用桌面 `ChatWindow`，对话和终端会话都渲染 `DockWork`。手机通过 `src/remote.rs` 调用任务快照、作答、重试、子任务详情和状态探测。桌面数据里丢失的委派，手机也缺少展示依据。手机使用底部弹层答关卡，安装管理仍在桌面。检查覆盖桥接命令、组件和状态转换，未用实体手机逐家跑完整工作流。

## 验证记录

| 检查 | 结果 | 解释 |
|---|---|---|
| 前端定向测试 | 34 个文件，467 项通过 | 包含手机、队列、任务栏、Lead、对话日志和架构检查。测试环境有 Canvas 提示，未覆盖视觉验收 |
| Rust 定向测试 | 614 项通过 | agent 86，宿主 308 + 51，reporter 169。常规宿主筛选中另有 19 项标记为忽略，以下实测单列 |
| 事件回放 | 15 个状态 | 记录实际输出，含漏分类的负例。相同结果只代表可复现 |
| 历史记录测试 | Kimi 已结束子任务可定位 227/229 | 没有运行中样本。部分 Claude Code 样本缺失而跳过，不能算通过实测 |
| Codex 0.179.0 | 在线答复通过 | 真实终端、本地模拟模型、预设临时关卡。答复被接受，同一会话显示下一轮回复并保留草稿。未验证自动创建关卡 |
| Kimi 2.10.1 | 原探针启动失败，修正临时副本后通过 | 当前提示是 `Trust this project?`，原探针只识别旧提示。临时终端还需应答光标位置查询。模拟模型下，空闲续跑保留草稿、忙时答复后继续、离线只保存且等待器退出均通过。仓库探针保持原样 |
| 类型和静态检查 | TypeScript、lint、cargo check、Clippy 和棘轮检查通过 | Clippy 输出中 ts-rs 提示忽略 patch_files_compat 的 serde 属性 |
| CLI 文案漂移检查 | 退出码 1，共 21 条未匹配 | 需要对照实际屏幕取证，一条未匹配不等于一个故障 |

漂移扫描覆盖 Claude Code 2.1.352（17）、Codex 0.179.0（1）、Kimi 2.10.1（0）、OpenCode 1.19.6（0）、Antigravity 1.5.31（0）、Grok 1.0.106（1）与 Qwen Code 0.29.1（2）。括号内为未匹配数。Claude Code 涉及计划提示、菜单、思考等级与查看器等，另外三家命中的是信任提示。Kimi 已出现扫描未覆盖的测试提示变更，零缺失也不能代替真机验证。

## 建议的验收顺序

| 顺序 | 工作 | 完成条件 |
|---|---|---|
| 1 | Kimi 和 OpenCode 子任务 | 对话、终端各回放单次、并行、失败、中断和重开。列表每次委派只出现一行。按调用或线程打开正确详情，读不到时明确说明。普通工具附带 ID 不得被当成委派 |
| 2 | Lead 可见性和答复送达 | 用默认账号与独立账号分别创建任务。工作区和项目根目录各一次。确认只在正确会话显示，手机作答一次，电脑同一会话只继续一次。受限目录、离线或无等待器时给出真实状态和下一步 |
| 3 | 后台命令 | 对每个能提供可靠信号的适配器验证启动、跨回合、成功、非零退出、中断、断线和重新打开。前台慢命令不进入后台，后台命令不占子任务数。面板、看板和手机状态一致 |
| 4 | 版本和能力回归 | 在 `src/acp/timeline.rs` 已有跨协议卡片测试旁加入子任务和后台样本，前端用相同日志验证任务栏。升级 CLI 时更新对应实机样本，并修正 Kimi 测试终端。独立后台会话和团队工作流另做产品范围评估 |

### 复核入口

前端在 `app/` 运行，Rust 在 `app/src-tauri/` 运行。离线命令要求本机已有依赖。真实 CLI 测试仅使用隔离目录和模拟模型，未在正在工作的开发实例上启动应用端到端测试。

```powershell
bunx vitest run DockWork.test TasksPanel.test LeadPanel LeadNotes.test About.leadProviders ChatWindow.chatBackground ChatWindow.subagentWrites journalFacts.test journalSteps.test subagentView.test subagentWaiting SubagentBlock runtimeRequest.test SubagentViewNotice architecture.test
bunx vitest run src/mobile/ ChatWindow.chatSlash.test ChatWindow.chatQueue.test ChatWindow.promptQueue.test usePromptQueue.test src/chat/journal.test src/views/chatsession/useJournal.test src/views/settings.inventory.test
node scripts/cli-drift.mjs
```

```powershell
cargo test --locked --offline -p meowo-agent --lib -- registry:: lead_install:: subagent background_shell background_task stop_background_inventory task_terminated --skip export
cargo test --locked --offline -p meowo-app --lib -- acp:: lead:: lead_native:: lead_runtime:: bg_inventory:: remote::tests:: --skip export
cargo test --locked --offline -p meowo-app --lib -- journal::tests:: lead_conversation::tests:: session_settings::tests:: --skip acp:: --skip export
cargo test --locked --offline -p meowo-reporter --lib -- lead:: lead_provider:: lead_mcp:: --skip export
cargo test --locked --offline -p meowo-agent --test subagent_live --test todo_live --test fleet_live -- --nocapture
```

Windows 上若 `agy` 不在 PATH，需让扫描命令能找到本机安装目录。桌面和手机完整交互、macOS、各家真实模型主动调用 Lead 的频率、聊天模式的关卡自动消费仍待实测。
