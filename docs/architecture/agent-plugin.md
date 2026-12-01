# Agent 插件架构

> meowo 提供能力,agent 声明自己用哪些。接一家 agent 有三种深浅,先从最浅的开始(2026-11 照 Orca 改造)。

## 接一家 agent:三种接法

改动量(2026-11-30 按本仓代码数的):

- 基础档:1 个文件(`catalog.rs`)、1 行声明。
- 家族:2 个文件(`family.rs` 加事件表与配置目录约 20 行,`catalog.rs` 的那一行加 `family:`)。
- 深度档:插件目录 + `plugins/mod.rs`、`id.rs`、`registry.rs`、`catalog.rs`、`rules/<id>.json`、`rules.rs`
  至少 7 处,见文末。

| 接法 | 要写什么 | 用户得到什么 | 例子 |
|---|---|---|---|
| 基础档 | 声明表加一行 | 新建会话能选中它、托管终端、名单上有卡片 | `ante`、`aider` 等 33 家 |
| Claude 兼容家族 | 那一行再加 `family:`(配置目录 + 事件表) | 上面这些 + hook 上报的运行/等待/结束状态 | `qwen-code`、`qoder`、`codebuddy` |
| 深度档 | `plugins/<id>/` 一个插件目录 | 对话页、审批卡、账号、模型切换、屏幕规则等全部能力 | `claude`、`codex`、`kimi`、`opencode`、`antigravity` |

怎么选:先看这家 CLI 有没有照搬 Claude Code 的 hook 契约(`<配置目录>/settings.json` 里的 `hooks`,
事件名和 stdin 负载都与 Claude 相同)。有就接成家族,没有就先接基础档。只有用户真的要对话页、审批卡
这些深度能力时,才写插件。

### 基础档:声明表加一行

`crates/meowo-agent/src/catalog.rs` 的 `basic_agents!` 里加一行,字段对照 Orca
`src/shared/agent-launch/catalog/tui-agent-config.ts`。每条怪癖旁边写 `// Why:`:

```rust
// Orca: Why: `ante --prompt` is headless (runs once and exits), so launch the bare TUI and inject after startup.
ANTE = basic {
    id: "ante",
    display_name: "Ante",
    detect_cmd: "ante",
    detect_cmd_aliases: &[],
    launch_args: &[],
    process_names: &["ante", "ante.exe"],
    newline_input: Some(NEWLINE_ESC_CR),
},
```

- 只在本机 PATH 上找得到可执行时才出现在新建页(`list_agents`),免得几十家没装的淹没列表。
- 它不接 hook,宿主拉起托管终端后自己建会话行并认领(`pty.rs` 的 `adopt_hookless`)。卡片状态的来源依次是:
  CLI 的 OSC 7501 自报(grok、pi、omp、kiro 会发);`rules/<id>.json` 的屏幕规则(可选,见下);
  都没有就只有「在跑/已结束」。
- 屏幕规则可选。已从 Orca 搬来 cursor、pi、omp、prime-agent、hermes 五家,只搬屏幕上有明确证据的部分。
  写法要点:基础档没有 hook 自报,而引擎在一条都没命中时回退空闲,所以每个文件末尾都要有一条低优先级的
  `hold` 兜底(认不出的画面保持当前状态),否则跑着的回合会被报成空闲。
- 还没搬的:cline(Orca 靠「输出停了才算空闲」防流式回复时误判,本引擎没有这个判定)、opencode2 与 dsh
  (Orca 那边只有名字标题或只有声明,没有能区分忙闲的证据)。
- 不解析对话,也没有遥测能力。
- 首次进目录会弹「是否信任」的 CLI,在行里加 `preflight_trust: Some(TrustPreset::<名>)`(Orca
  `preflightTrust`)。表里只写用哪个预设,怎么写在 `trust.rs` 的 `TrustPreset`。现有 Kimi 和 Cursor:
  ```rust
  CURSOR = basic {
      // ……
      preflight_trust: Some(crate::trust::TrustPreset::Cursor),
  },
  ```
  所有预设都不凭空建 agent 的目录,也不预写磁盘根和主目录。同一家某个版本没有信任屏时,在插件变体上
  把 `preflight_trust` 设成 false(kimi 旧 Python 版就是这样)。Orca 另有 claude、codex、antigravity、
  copilot、qoder、qwen 的预设,这里还没搬:这几家要么由屏幕识别出信任卡让用户点,要么写的是用户的
  主配置文件,改之前要先取证。
- 安装信息写在 `install_guide.rs` 的 `GUIDES`,每家一行(测试守着「声明表里每家都有」):官网,加上
  官方安装命令(数据取自 Orca 的 `agent-session-setup-commands.ts`)。没装的 agent 在设置 › 账号与用量里
  列出:有本平台命令的点「安装」在终端里跑它,装好后 Meowo 刷新 PATH 自动识别;没有命令的只给官网。
  ```rust
  cmd("kilo", "https://kilo.ai/docs/cli", "curl -fsSL https://kilo.ai/cli/install | bash"),
  npm("cline", "https://docs.cline.bot/cline-cli/overview", "npm install -g cline"), // Windows 也能跑
  both("devin", "https://devin.ai/cli", "<POSIX 命令>", "<官方 install.ps1 地址>"),
  row("aider", "https://aider.chat/docs/"), // 只有官网
  ```
  深度档插件声明了 `install_script` / `direct_install` 的,仍由 Meowo 在后台装,不走终端。

### Claude 兼容家族:再加 `family:`

在 `crates/meowo-agent/src/family.rs` 写这家的事件表和配置目录,照 Orca 各家的 `hook-service.ts`:

```rust
/// Orca `qwen-code/hook-service.ts`:「Qwen's hook enum is authoritative」。
pub static QWEN_CODE_EVENTS: [HookEvent; 12] = [
    HookEvent::plain("SessionStart"),
    // ……
];
pub const QWEN_CODE: ClaudeFamily =
    claude_family(Some("QWEN_CONFIG_DIR"), &[".qwen"], &QWEN_CODE_EVENTS);
```

然后在声明表那一行加 `family: crate::family::QWEN_CODE,`。

- 接线复用 Claude 的 settings.json 写法,只是命令带 `--provider <id>`。只在这家的配置目录存在时才接,
  用户自己的 hook 不动。卸载 Meowo 时 `uninstall-cleanup` 只摘 Meowo 写的条目。
- 事件表以这家 CLI 自己的文档为准,不照抄 Claude 的(Claude 的版本门槛、statusLine 都不适用)。
- 家族只继承状态与托管终端。对话页、审批卡依赖各家私有的日志格式和界面,要做就升级成深度档。

### 深度档:写插件

新增 `plugins/<id>/` 目录,实现 `AgentPlugin` 里需要的能力槽,在 `registry.rs` 的 `DEEP` 表登记一行,
声明表里加一行深度行(`catalog.rs`,显示名、进程名、恢复参数、输入怪癖、信任预设从那里读)。插件变体里
`LaunchSpec` 的可执行名直接引用表里的 `detect_cmd`(深度行是 `const`,写成
`stem: crate::catalog::KIMI.detect_cmd`);变体接受 PATH 时,表里的别名也会在 PATH 上找。安装目录这类按版本
变化的位置仍写在变体里。表里的 `launch_args` 只给基础档用,深度档的启动参数由插件的 `extra_launch_args` 算。具体步骤见文末
「加一个 agent 要动哪些文件」。

另外三件事和接法无关,深度档按需接:

- **屏幕状态规则**:写在 `crates/meowo-agent/rules/<id>.json`,每条带 `why`,并在 `rules.rs` 的 `BUNDLED`
  登记。改了规则要把 `BUNDLED_VERSION` 加一,再用 `scripts/bundle-agent-state-rules.mjs` 打包,发到
  Release 的 `agent-state-rules-engine-<引擎版本>` tag 下。已装的客户端每 4 小时拉一次,不用发版。
  用户可以写 `~/.meowo/agent-state-rules/override.json` 覆盖。
- **hook 上报**:hook 命令一律是 meowo-reporter。它把落库交给 App 的本地 HTTP 服务
  (`hook_server.rs`,`MEOWO_HOOK_PORT`/`MEOWO_HOOK_TOKEN`,App 重启后读 `~/.meowo/agent-hooks/endpoint.json`
  重新找到);App 不在时就地落库。插件不需要为此写任何东西。
- **对话界面(ACP)**:在插件里实现 `acp()`,返回一份 `AcpLaunchSpec`(参数、环境变量、最低版本、
  权限档位到 mode 值的映射)。见 `plugins/kimi/mod.rs` 的 `ACP`。

## 为什么要改

现状下,「一个 agent 是什么」这件事被切成五份,分住四个 crate:

| 碎片 | 位置 | 管什么 |
|---|---|---|
| `ProviderKey` 枚举 | `meowo-store/models.rs` | 身份 |
| `AgentPlugin` | `meowo-agent/plugins/*.rs` | 变体 / 路径 / hooks 规格 / 鉴权 |
| `Agent` | `meowo-reporter/agent.rs` | 进程名 / resume / stop 正文 / context / rename / 安装脚本 |
| `ProviderSetup` | `app/setup/mod.rs` | 接线副作用(amend / after_write) |
| `ProviderAccount` | `app/account/mod.rs` | 账号 / 用量 |
| `PROVIDERS` 表 | `app/src/providers.tsx` 等 | 展示名 / 图标 / 品牌色 |

四个 trait **每个都自带 `key()` 和自己的 `ALL` 注册表**,再靠三个 "enum↔registry" 绊线单测把碎片钉在一起。
测试能钉住,恰恰说明它们本该是一个东西 —— 这不是抽象,是同一个抽象被复制了四遍。

具体病灶:

- `ProviderKey::from_str` 未知降级为 `Claude`。历史 DB 里任何未知 provider 的会话会被**静默改写**成 claude。
- `lib.rs` 的 `install_for` / `repair_provider_hooks` 是两处硬 `match`,靠编译错误提醒补 arm。
- `About.tsx` 的 `provider === "claude"` 特判 + `styles.css` 的 `--cc-claude`:claude 的品牌色被写进了框架。
- `setup::Amend` / `AfterWrite` 已经是 per-agent 的函数指针,却住在 app 的 setup 模块而非插件里。

## 三条原则

1. **身份是字符串,不是枚举。** 唯一身份类型是 `meowo_agent::AgentId`。`meowo-store` 不认识任何具体
   agent,provider 列存原样字符串;未知 id 原样保留,绝不降级。加 agent 不再需要动 DB 层。

2. **能力是槽位,不是方法。** 一个 `AgentPlugin` 通过能力查询暴露自己支持什么,不支持的返回 `None`,
   由框架降级 —— 而不是让每个 agent 实现十几个方法、其中一半返回 `false`。

3. **IO 是注入的端口,不是直接依赖。** 插件层保持纯声明 + 纯函数。要联网 / 读 keychain / 原子写盘的
   能力,通过宿主注入的端口完成。于是账号、接线这些「重」能力也住得进插件,而插件 crate 依然不依赖
   tauri、不依赖 reqwest。

## 目标形态

```
meowo-agent/
  src/
    api/                  能力 trait + 端口 trait + 数据类型。零 IO 依赖
      caps.rs             AgentPlugin + 各能力 trait
      ports.rs            HttpPort / FsPort / KeychainPort
    plugins/
      claude/
        mod.rs            身份 + 变体表 + 能力装配
        account.rs        impl AccountCap —— 只用注入的 HttpPort
        setup.rs          impl WiringCap —— amend(statusLine)
        telemetry.rs      impl TelemetryCap —— transcript 标题解析
      kimi/ ...
      codex/ ...
    registry.rs           static ALL —— 加 agent 只在此补一行
```

`meowo-store` / `meowo-reporter` / `meowo-app` 都只消费同一张注册表。app 负责在启动时注入端口实现
(reqwest / keychain / 原子写),reporter 注入一套最小实现。

### 能力槽位

```rust
pub trait AgentPlugin: Sync {
    // ── 必填:身份 ──
    fn id(&self) -> AgentId;
    fn descriptor(&self) -> &'static Descriptor;   // 展示名 / 品牌色 / 图标 SVG
    fn variants(&self) -> &'static [Variant];      // 变体表(路径/hooks 规格/鉴权/启动)

    // ── 选填:能力。不支持返回 None,框架降级 ──
    fn launch(&self)    -> Option<&dyn LaunchCap>    { None }  // resume/launch argv、安装脚本
    fn wiring(&self)    -> Option<&dyn WiringCap>    { None }  // amend / after_write
    fn telemetry(&self) -> Option<&dyn TelemetryCap> { None }  // stop 正文 / context / transcript / rename
    fn terminal(&self)  -> Option<&dyn TerminalCap>  { None }  // 进程名 / 标签标题 / tab token
    fn account(&self)   -> Option<&dyn AccountCap>   { None }  // 账号 / 用量
}
```

对比现状:`writes_tab_token()` 返回 `false`、`transcript()` 返回 `None`、`usage_supported()` 返回
`false` 这些「我没有这个能力」的表达,现在统一成能力查询返回 `None`。codex 不支持 rename,就不实现
`TelemetryCap::write_rename`;kimi 不需要 amend,就不提供 `WiringCap`。

> **勘误(2026-08-11)**:上面代码块是设计时点的形态。落地后槽位持续生长,`launch()`/`terminal()`
> 两个名字已不存在,现有 `direct_install`/`launch_options`/`chat_ui`/`profile`/`screen_rules`/
> `telemetry`/`runtime`/`account`/`api_key_login`/`wiring`/`proxy`/`relay`/`custom_commands`/
> `cross_account_session` 等 14+ 个槽。**权威清单以 `crates/meowo-agent/src/registry.rs` 的
> trait 定义与 `plugins/mod.rs` 的接入指南 rustdoc 为准**,本文档不再逐槽追认。

### 端口

```rust
pub trait HttpPort: Sync {
    fn get_json(&self, url: &str, headers: &[(&str, &str)]) -> Result<serde_json::Value, PortError>;
    fn post_form(&self, url: &str, body: &str) -> Result<serde_json::Value, PortError>;
}
pub trait FsPort: Sync {
    fn write_atomic(&self, path: &Path, text: &str) -> Result<(), PortError>;
    fn backup_once(&self, path: &Path);
}
pub trait KeychainPort: Sync {
    fn read(&self, service: &str, account: &str) -> Option<String>;
    fn write(&self, service: &str, account: &str, secret: &str) -> Result<(), PortError>;
}
```

端口以 `&dyn` 传入能力方法,不做全局单例 —— 测试可注入假实现,插件层的单测不再需要真网络。

> **勘误(2026-08-11)**:`FsPort` 最终**没有实现**——Phase 3 落地时认定 `fsutil::write_atomic`
> 是纯 `std`、临时目录即可测,做成端口只会平添间接层(见下文 Phase 3 落地记录)。现存端口只有
> `HttpPort` 与 `KeychainPort`。

### 前端零 agent 知识

后端暴露 `list_agents() -> Vec<AgentDescriptor>`:

```jsonc
{ "id": "claude", "display_name": "Claude Code", "installed": true }
```

**图标与品牌色不下发。** 原本设想 descriptor 带 `icon_svg` 与 `brand_color`,实现时撞上两个事实:

- kimi 的 logo 是**位图 PNG**(渐变颗粒纹理,矢量化会失真)。有条 commit 特意把它从 base64 内嵌改成
  静态资源;为了"下发"再塞回 base64 是倒退。
- claude 的品牌橙在浅色/深色主题下取**不同明度**(`#d97757` / `#b0532f`)。这是 meowo 的视觉决策,
  不是 agent 的定义,一个字符串字段表达不了。

结论:**图标和颜色是资产,不是数据。** 它们留在 `providers.tsx` 的资产表里,以 id 为键。加一个 agent
仍要在那里加一项(总得有人提供图标),但前端**不再有任何 agent 的逻辑分支**。

descriptor 也**不带 `capabilities`**:前端目前没有一处按能力分支,不臆造字段。真需要时再加。

据此删除:`providers.tsx` 的 `PROVIDERS` 表(退化为纯资产表)、`api.ts` 的 `ProviderKey` 联合类型与
`PROVIDER_KEYS`、`About.tsx` 的 `=== "claude"` 特判、`styles.css` 里 `.stk-agent { color: var(--cc-claude) }`
这类给所有 agent 抹上 claude 橙的规则、`i18n` 的 `agentClaudeCode` / `agentKimiCode` / `agentCodex` /
`providerClaudeCode` 四条(产品名不翻译,zh/en 值本就完全相同)。`noAgents` 文案不再点名三家。

未知 id 一律**中性兜底**:显示 id 本身 + 灰色占位徽标。旧的 `providerConfig` 未知时回退
`PROVIDERS.claude`,于是一个本版本不认识的 agent 会顶着 Claude 的赤陶徽标出现在卡片上。

## 迁移阶段

每一阶段独立编译、独立测试通过、可独立发布。

| 阶段 | 内容 | 验收 |
|---|---|---|
| 1 ✅ | **身份收敛**:删 `ProviderKey`,全仓改用 `AgentId`;store 的 provider 列退化为字符串;修掉未知降级 claude 的 bug | 三个 enum↔registry 绊线单测中的两个变得无意义并删除 |
| 2 ✅ | **注册表合一**:reporter 的 `Agent` trait 折进 `AgentPlugin`;transcript 抽象迁出 store;`lib.rs` 两处硬 match 消失 | reporter 不再持有第二张注册表 |
| 3 ✅ | **端口注入**:定义 `ports.rs`;account 的联网逻辑与 setup 的 amend/after_write 搬进 `plugins/<id>/` | app 的 `account/` 与 `setup/` 只剩端口实现与编排 |
| 4 ✅ | **前端描述符**:`list_agents()` 下发;删前端三张表与 claude 特判 | 前端只剩一张视觉资产表,无 agent 逻辑分支 |

### Phase 2 落地记录

`meowo-reporter` 的 `Agent` trait 是 `AgentPlugin` 的一份影子副本(同样的 `key()`、同样的 `ALL`),
两者靠一个配对单测钉在一起。合并后:

- **声明式的**(进程名、resume 子命令、安装脚本、是否写标签标题/token)成了 `AgentPlugin` 上带默认值的方法。
- **有逻辑的**(Stop 正文/模型、上下文占用、transcript 规格、重命名回写)进了 `TelemetryCap` 能力槽,
  不支持就返回 `None`,由调用方降级。
- resume/启动 argv 不再各 agent 手写:`resume_argv()` = `launch_argv()` + 声明的子命令 + session_id,
  杜绝「能启动却恢复不了」。
- 能力方法不接 reporter 的 `HookEvent`(它依赖 `meowo_store::TodoInput`,会让插件层反向依赖 DB 层),
  改传只含所需字段的 `HookContext`。

`meowo-store` 现在只剩 `error` / `migrations` / `models` / `query` / `store` 五个模块,不认识任何 agent。

### Phase 3 落地记录

`ProviderAccount` 与 `ProviderSetup` 住在 app 里,只是因为它们要联网(`ureq`)、要读 macOS Keychain
(`security` 子进程)、要 `db_path()`。这三样都是端口该隔离的东西:

- **`HttpPort` / `KeychainPort`** 由宿主注入。`meowo-agent` 因此不依赖 `ureq`,插件的单测注入假实现
  就能跑(`NoHttp` 用来断言「不该联网的路径确实没联网」)。
- **`WiringContext`** 传入 `meowo_dir` 与 sidecar 路径,插件不必认识 `db_path()`。
- **`fsutil::write_atomic` 刻意不做成端口**:它是纯 `std`,测试拿临时目录就能覆盖,注入只会平添间接层。
  端口留给真正不可测的外部世界。

顺带修正两处分层错误:

1. **缓存与限频原本被三个 agent 各抄一份**。那是「meowo 怎么管用量」的策略,不是「某个 agent 怎么查
   用量」的知识。现在 `AccountCap::fetch_usage` 只负责去 API 拿一次,读缓存/判鲜/写回统一在编排层。
2. **kimi 经 `super::codex::` 横向引用** codex 的 `decode_jwt_payload` / `unix_to_iso8601`。
   一个插件依赖另一个插件是错的方向,提到了 `meowo_agent::codec`。

claude 的六处 `#[cfg(target_os = "macos")]` 收敛成一次 `ports.keychain.available()` 运行时判断,
两条分支在任意平台都可测。`app/src-tauri` 的 `sha2` 与 `toml_edit` 依赖随之删除。

一个能力**不需要某个端口就不碰它** —— codex 的 `fetch_usage` 不用 `ports.http`,因为它的 rate_limits
就写在本地 rollout 里。这正是能力槽的意义。

### Phase 4 落地记录

`useAgents()` hook 把名单取用收成一处。顺带发现 Sticker 自己又拉了一遍安装列表(`availableAgents()`),
与账号页重复 —— `list_agents()` 一次带回 `installed`,那个请求整个删掉了。

对话页的斜杠命令补全与快速切模型预设后来也从前端硬编码表迁走,但**没有**进静态描述符,而是
按会话查询的动态接口 `agent_chat_ui(provider, cwd)`(见 `chat_ui.rs`):插件声明的内置表
(`slash_commands()` / `model_presets()`,按变体) ∪ 从安装实况**发现**的自定义命令
(`CustomCommandSpec`:claude 的 `commands/*.md`、codex 的 `prompts/`、opencode 的
`command/`,含项目级目录),外加宿主探测的 CLI 版本
(`--version`,进程级缓存)。装了新命令、换了版本,下一次打开会话就反映。

旧的前端硬编码表给未知 agent 落一份通用 fallback —— 而 fallback 恰恰撒谎:opencode 的对应命令是
`/models` 而非 `/model`。现在未知
agent 得到的是「不补全、不给菜单」的诚实降级;模型预设只有 claude 声明(唯一 `/model` 接受
内联参数的 CLI,别家是交互式菜单,在对话页发出去用户什么也看不见)。内置命令的描述文案仍留
前端 i18n(翻译是前端资产);自定义命令的描述从命令文件头里读(那是用户写的数据,不是翻译)。

「能力由安装的 CLI 决定」的边界也如实记下:五家 CLI 都没有「自述能力」的接口(没有任何
`list-commands`),内置表这份知识只能由插件整理,可动态化的是**选表与发现**;版本已随
`ChatUiContext` 传入插件,真出现版本分叉时加分支即可,不必改接口。

新建会话的**启动选项**走同一条路(`launch_options.rs`):插件声明「选择 → CLI flag」的映射表
(claude 的 `--model`/`--permission-mode`,codex 的 `--full-auto`/`--sandbox`,antigravity 的
`--mode auto|accept-edits|plan`),经 descriptor 下发,面板照表渲染。前端只回传 choice id,
`resolve_launch_args` 按声明表翻译成 argv——未知 option 被忽略、未知 choice 落默认,
**用户输入在任何分支下都进不了命令行**。默认项一律不传 flag(「默认」的诚实含义是「行为由
CLI 自己决定」,不替它猜);模型名随版本频繁更迭的 codex **不声明**模型栏,antigravity 的模型清单在运行时用
`agy models` 现查(`model_catalog_command`),不写死;kimi/opencode
未调研到稳定 flag、如实不声明——给一个点了会启动失败的下拉,比不给更糟。

`--cc-claude` 变量本身**保留**:它是 claude 的品牌色资产。拔掉的是 `.stk-agent { color: var(--cc-claude) }`
这条规则——它给**所有** agent 的徽标容器抹上 claude 的橙,只因为 kimi/codex 恰好用固定色、不吃 `color`。
任何新 agent 只要用 `currentColor` 绘制徽标就会被染成橙色。改由 `tintStyle(id, connected)` 按 agent 注入,
断开态不给 tint(inline style 优先级高于 class,给了就盖掉 `.stk-agent-off` 的灰)。

## 验收:加一个 agent 要动哪些文件(以 antigravity 为例)

目标是「加一家只动插件目录 + 注册表」。2026-11 用 antigravity(`agy`)替换 gemini 时,大部分做到了,
但有几处为 agy 的特殊形状改了插件目录以外的地方,下面如实列出。

**插件与注册表**:

1. 新增 `crates/meowo-agent/src/plugins/antigravity/`(`mod.rs` 必需;hook 负载改写、
   模型清单、对话库读取、遥测各自一个文件 —— 不需要的能力就不声明,比如 antigravity 没有
   `account.rs`,auth 为 `None`)
2. `plugins/mod.rs` 加一行 `pub mod antigravity;`,`id.rs` 加 `ANTIGRAVITY`,
   `registry.rs` 的 `DEEP` 补一行 `&ANTIGRAVITY`
3. `catalog.rs` 加深度行 `ANTIGRAVITY`(显示名、进程名、恢复参数、换行与中断怪癖,每条附 Why)
4. 屏幕规则写 `rules/antigravity.json`,在 `rules.rs` 的 `BUNDLED` 登记

> 第 3、4 步是 2026-11 照 Orca 改造后的结构:当初接 antigravity 时这些还写在插件里的 Rust 常量中,
> 改造时搬了出来。下面列的其余改动是当时的原样记录。

**插件目录以外,这次实际改动的地方**:

- `config.rs` 新增 `ConfigFormat::AgyJson`:agy 的 hooks 写在全局 `~/.gemini/config/hooks.json`,
  顶层是「命名 hook → 事件 → handler」,和已有格式都不一样。Meowo 只占顶层 `meowo` 一个键。
- `registry.rs` 新增能力槽 `AgentPlugin::normalize_hook_payload`(返回 `HookPayload::Keep` /
  `Rewrite` / `Ignore`,默认 `Keep`):agy 的负载是 camelCase,还会把 App/IDE 的会话送进同一个 hook,
  只靠事件名翻译接不上。改写逻辑在插件里,宿主不按身份分支。
- `meowo-reporter/src/main.rs` 在解析负载之前调用这个槽;`Ignore` 时什么都不写,以 0 退出。
- `mcp_config.rs`:agy 会先建一个 0 字节的 `mcp_config.json`,空文件当作空配置处理。
- 前端:`providers.tsx` 的资产表换成 antigravity 的图标;`islandParts.tsx` 的品牌色表、
  `Onboarding.tsx` 的 agent 列表、`i18n/zh.ts` 与 `i18n/en.ts` 的启动模式说明和工具名各改一处数据。
  这些都是纯数据,不加也不会崩,只是显示中性徽标和 id 字符串。
- Lead 接入:`lead_install.rs` 给 `LeadCap` 加了 `asset_root`(agy 的 hook 与审查角色在数据目录的上一层,
  相对路径又不许带 `..`)和 `LeadHookFormat::AgyJson`(Lead 的 hook 占 hooks.json 顶层 `meowo-lead` 一块);
  `meowo-reporter/src/lead_provider.rs` 的 Lead 适配把 gemini 分支换成 antigravity:负载同样先经
  `normalize_hook_payload`,写挂起关卡前在 PreToolUse 要求先起等待器,回合结束用 Stop 的
  `{"decision":"continue"}` 交答复或补起等待器。
- `retired.rs`(新模块):退役的 gemini 留在 `~/.gemini` 里的 Meowo 接线(hooks、MCP、Lead 文件、Lead 改过的设置),
  宿主启动与卸载器各清一次,只动带 Meowo 标记的条目。

`meowo-store` 零改动。

守住「不按身份分支」的测试:`providers.test.tsx` 断言未知 agent 走中性兜底且**不等于** claude 的图标;
`api.newsession.test.ts` 断言 `listAgents()` 原样透传后端下发的未知 id、`agentName()` 未知回退成 id 本身。
已退役的 `gemini` 现在就是这样一个未知 provider:旧库里的 gemini 会话显示中性图标和原样的名字,不崩。
