//! 远程访问桥：局域网/Tailscale 内的手机浏览器经 HTTP 使用对话页。
//!
//! # 威胁模型与安全基线（审计从这里开始）
//!
//! 与 pty.rs 的 attach broker 不同，本服务**默认监听所有网卡**——全程明文 HTTP，
//! 网络层安全交给绑定面收敛与局域网/Tailscale 假设（文档明示：公网勿开）。绑定面
//! 由 `remote_access_bind` 设置收敛（settings.rs）：all（0.0.0.0，缺省兼容）/
//! loopback / tailscale；tailscale 模式找不到接口**拒绝启动**，绝不静默回退 0.0.0.0。
//! 应用层只保两件事：
//!
//! 1. **token 门**：`/rpc` 走 `X-Meowo-Token` 头、`/file` 走 `?token=` 查询串
//!    （`<img src>` 发不了自定义头），常量时间比较。token 由 [`generate_token`]
//!    严格生成（OS RNG 失败即拒绝；pty.rs 的 broker token 也复用它——只听 loopback
//!    不等于可以接受可预测的弱随机）。静态资源不鉴权（构建产物无秘密）。
//! 2. **命令白名单（default-deny）**：`/rpc` 只放行 [`BRIDGED_COMMANDS`]。以下
//!    类别**明确拒绝**，新增放行项时逐条对照：
//!    - 密钥类：`get_relay_secrets` / `set_relay_secret`（明文 API key）
//!    - 设置写：`set_settings`（可反手打开更大的暴露面）
//!    - 宿主执行类：`open_url` / `open_link` / `open_path_with` / `open_project_dir`
//!      / `reveal_path_in_file_manager` / `open_attached_terminal`（在宿主机开程序）
//!    - 窗口几何/桌面语义：`snap_*` / `open_chat_window` / `confirm_dialog` 等
//!    - 登录/安装类：`login_agent` / `install_agent` 等；桌面的更新三命令 `check_update` /
//!      `download_update` / `install_downloaded_update`（手机走下面「例外」里的 remote_update_*）
//!    - 未列明的文件浏览与 `git_*` 命令（任意本地文件读，default-deny）
//!
//! 例外（2026-11-04 用户决定）：`file_mention_candidates` 放行，供输入框 `@` 补全。它只回
//! 文件/目录名、不读文件内容，目录同样过 `ensure_session_dir`；子目录浏览经 `resolve_inside`
//! 拦住 `..`、绝对路径和指向外面的链接。
//!
//! 例外（2026-12-07 leader 选「仅限会话与挂载目录」；同日用户同意扩到子目录与相关 worktree）：
//! `list_dir_entries` / `read_file_text` / `read_image_preview` / `search_project_files` 放行，统一经
//! `ensure_file_root` 把根目录限制为会话 cwd、该虚拟工作区登记的实体目录、`git::related_roots`
//! 列出的相关仓库（与「更改」同一份），或它们的子目录；锚点和目标都过数据目录规则（见
//! `workspace::authorize_file_root_at`）。实际文件仍由 `resolve_inside` 规范化并限制在根内。
//! Agent 的可写目录与远程可读目录只在 Workspace 中共享目录事实，不共享权限结论。
//!
//! 例外（2026-10-31 用户决定，对照 Kimi 手机端的改动列表）：`git_diff_summary` /
//! `git_file_diff` 放行，但两道收口——目录必须是某会话的 cwd 或附加目录
//! （store `is_session_dir`，逐字比较）；单文件 diff 的路径必须出现在该目录此刻的
//! 改动清单里，未跟踪读盘只认状态为 U 的条目。手机端因此只能看 agent 工作目录里
//! 「改了什么」，不能借它读任意文件。
//! 2026-11-09 扩到多仓库（`git_changes_overview`，会话开在父目录、或 agent 新开 worktree 时）：
//! 远程端只放行和会话目录**相关**的仓库——它所在仓库、该仓库的 worktree、它下一层的仓库
//! （`git::related_roots`）；单文件 diff 带 `sessionCwd` 时按这份清单收口，带 `base` 时文件
//! 必须在「已提交未合并」清单里、base 必须等于 overview 算出的那个。
//!
//! 例外（2026-11-09 用户决定：手机与桌面能力一致）：「更改」面板的写操作 `git_stage` /
//! `git_unstage` / `git_discard` / `git_commit` 放行。不扩大风险面：手机本就能经
//! `write_managed_terminal` 往 PTY 写任意按键（等于在宿主执行任意命令）。收口与 `git_file_diff`
//! 同一套——目录必须是会话目录或它的相关仓库（`related_roots`）；暂存 / 取消暂存 / 放弃的路径
//! 必须在该仓库此刻的改动清单里，由命令本身校验（`git/not_in_changes`），远程端不能借「放弃」
//! 删任意文件。`git_changes_overview` 的 `commands` 只是会话命令文本，用来在相关仓库里挑本会话
//! 用过的那些，不会把相关仓库之外的目录带进来。
//! 2026-11-10 起摘要把文件多的未跟踪目录折成一条 `dir/`：点开它的 `git_untracked_dir_files` 放行，
//! 目录条目、目录里的文件同样由命令按此刻的清单校验；同一行的「加入 .gitignore」（`git_ignore_dir`）
//! 改的是仓库配置文件，不放行。
//! 2026-11-10（leader 定：手机端全部放开）：推送 / 开 PR / 看 CI / 合并（`git_push_start` /
//! `git_job_status` / `git_forge_status` / `gh_pr_create` / `gh_pr_merge`）放行，目录收口同上；推送只给
//! 后台任务形式（手机 RPC 等不了首推），合并前后端重查检查与头提交（forge.rs），二次确认在界面上。
//! 同日做空第二轮：多个 GitHub 远端时选 PR 开在哪个仓库（`forge_choose_repo`，只写 ~/.meowo/forge.json
//! 里这个仓库的一条选择）放行，手机上也能选，不推用户回电脑或终端。
//!
//! 例外（2026-11-11 UI 优化，按「不推用户去桌面端」的定案）：`repair_provider_hooks` 放行。
//! 它只做 Meowo 每次启动都会自动做的那件事——把 reporter 接入项写进已识别 agent 的配置
//! （`setup::apply_provider`，首次写前备份、其余配置原样保留），provider 只认已注册的 agent id，
//! 不接受路径或任意内容。比白名单里早已放行的 `write_managed_terminal`（等于任意命令）窄得多，
//! 不扩大风险面；此前手机新建会话碰到「尚未接入」只能写「请在桌面端处理」（UI 调研 m10）。
//! 登录（`login_agent`，要在宿主拉起终端与浏览器授权）、安装（`install_agent`）仍拒。
//!
//! 例外（2026-11-09 用户决定，Lead 工作流关卡 B）：`lead_task_snapshot` / `answer_lead_gate`
//! 放行，供手机看任务进度、回答关卡。两道收口：目录先过 `ensure_session_dir`；后端只按约定
//! 读 `.lead/active` 指向的任务目录（slug 只允许字母数字与 `.-_`，拒绝 `..`），只写该目录下的
//! `gate.json`。通用 `read_file_text` 不借这条 Lead 通道开放，只走上述工作区授权。
//!
//! 例外（2026-12-06 用户要求「在手机上也能够点击更新，然后远程把这个更新好」）：
//! `remote_update_status` / `remote_update_check` / `remote_update_start` 放行（remote_update.rs）。
//! 三条都不收参数：只装当前通道清单给出的版本，回退模式不生效，安装包照常过 updater 内嵌公钥的签名
//! 校验——手机端指定不了版本、地址或安装包。后果是电脑上的 Meowo 重启、运行中的会话中断，和已放行的
//! `stop_managed_terminal` 同级，界面上先确认。
//!
//! 例外（2026-12-24 用户决定：手机上也能看和处理子任务）：`delegation_tasks` / `delegation_history` /
//! `delegation_session_links` / `delegation_act` 放行。请求只带会话 id 和业务内容，执行者、目录、账号都由
//! 宿主解析；`delegation_act` 只收用户自己的六种操作（答复、退回、暂停、继续、停止、验收），派发和重派
//! 不在其中。比已放行的 `send_acp_prompt`、`stop_acp_session` 窄，不扩大风险面。
//!
//! 注意：白名单内的 `write_managed_terminal` 本身就等于「在宿主机上执行任意命令」
//! （往 agent CLI 的 PTY 写任意按键）——这是产品功能（远程发消息/打断/答题），
//! 不是疏漏；它成立的前提正是上面的 token 门 + 网络层假设。
//!
//! `stop_managed_terminal`（结束会话）曾列在拒绝面（「远端不给杀会话」）。2026-09-04 改为
//! 放行：用户实际需要在手机上结束会话；且拒绝它并不构成安全边界——`takeover_managed_terminal`
//! 本就先杀旧进程，`write_managed_terminal` 更能直接送 Ctrl+C / `exit`。它只作用于本会话的
//! 进程树（托管 PTY 或按 pid 兜底的孤儿），仍不是宿主级生杀。
//!
//! # 与 Tauri command 的耦合约定
//!
//! 桥接臂直接调用各 `#[tauri::command]` 函数本体（`app.state::<AppState>()` 取
//! State，先例见 lib.rs `install_downloaded_update` / watch.rs）。参数结构体
//! `rename_all = "camelCase"` + `deny_unknown_fields`，与前端 invoke 的调用契约
//! 逐名对齐；返回值原样透传 serde 结果（DTO 的 case 本就不统一，桥不做二次加工）。
//! 若某命令日后新增 `Window` 参数，这里会**编译期变红**——显式耦合，属预期。
//!
//! 例外：`new_session` 的返回值与桌面契约刻意分叉——桌面回 ()（reveal_session 即导航），
//! 桥透传临时负 id 供移动页选中新会话（详见该臂注释）；参数契约仍逐名对齐。
//!
//! 反例教训（2026-08-31）：api.ts 给 `newSession` 加 `extraDirs` 时没同步桥臂，
//! deny_unknown_fields 把手机端每次新建会话都打成 400（字段空也发 `[]`，无可选豁免）。
//! **改 api.ts 的 invoke 传参时必须同步对应臂的参数结构体**（meowo_protocol::bridge）。
//! 2026-11-10 起契约不再人肉对齐：结构体经 ts-rs 导出 `generated/contracts/bridge/*.ts`，
//! api.ts 每个桥接 invoke 写 `satisfies <结构体名>`，多键、少必填键 tsc 直接报错；
//! tests::api_ts_bridged_invokes_satisfy_their_arm_args 钉住「每个带参臂都有 satisfies 且类型名对得上」。
//! tests::every_bridged_command_sample_payload_parses 的样例 payload 保留，管的是 null/缺键这类
//! 运行时形态（类型层管不到）。

use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, Mutex};

use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use tauri::Manager;

pub(crate) mod direct;

/// token 最短长度（十六进制字符数，= 16 字节熵）。手改 settings.json 塞短 token 属
/// 自毁行为，这里拦下：门都不开，好过开一扇纸门。generate_token 产出 64 位。
const MIN_TOKEN_LEN: usize = 32;

/// `/rpc` 允许的 body 上限：save_pasted_attachment 的 base64 上限 ~43MB（chat.rs
/// PASTE_MAX_BYTES 32MB × 4/3），取 48MB 留 JSON 包装余量。
const MAX_BODY_BYTES: usize = 48 * 1024 * 1024;

/// `/rpc` 放行名单（default-deny 的唯一事实源）。dispatch 的 match 漏了这里的项会
/// 落 `_` 臂回 404——fail-closed；反向（match 有、名单没有）根本进不了 match。
/// 名单按对话页组件树的实际调用集合收敛（ChatWindow/ChatSidebar/NewSessionPage
/// /chat/*），不是「所有无害命令」——用不到就不开。
pub(crate) const BRIDGED_COMMANDS: &[&str] = &[
    // 会话列表/侧栏
    "get_live_sessions_page",
    "get_live_sessions_counts",
    // 会话管理页（只读；批量标记完成复用 set_archived）
    "get_session_admin_page",
    "get_session_lineage",
    "search_chat_transcripts",
    "recent_cwds",
    // 虚拟工作区：手机侧栏、新建页显示名字和「N 个文件夹」，也能新建、编辑（2026-12-06 用户在手机上
    // 找不到新建入口）。挂的目录照样过后端 dir_rule；手机本来就能在任意目录开会话，不多给能力。
    "workspace_list",
    "workspace_create",
    "workspace_update",
    // 工作区「事项」（主线）：手机与桌面共用同一套事项状态、进展台账与截图。
    "item_list",
    "item_get",
    "item_create",
    "item_update",
    "item_set_done",
    "item_delete",
    "item_link_session",
    "item_set_ledger_status",
    "item_split_ledger",
    "item_merge",
    "item_save_image",
    "hide_workspace",
    "pin_workspace",
    "rename_session",
    "set_archived",
    // 已合并 worktree 的清理（2026-11-09 用户决定手机端同样提供）：只收会话 id 不收路径，
    // 能删的只有某条会话自己的 worktree，判定（PR 已合并、无改动、无未推提交…）全在桌面端做，
    // 和桌面端同一套；占用进程要用户确认后才结束。
    "worktree_status",
    "remove_session_worktree",
    "list_cleanable_worktrees",
    // 没有会话的 worktree（agent 在 Bash 里自己建的）按目录删：后端只认清理清单里出现过的目录，
    // 判定和上面同一套，借它删不了任意路径（2026-12-09 自动清理）。
    "remove_worktree_path",
    // 侧栏手动排序（手机长按拖动）：只改顺序，不碰会话内容与其它设置。
    "move_session_rank",
    "set_workspace_order",
    // 手机设置面板的两个开关：各只改一个字段，set_settings 仍然禁止。
    "set_keep_awake",
    "set_push_paused",
    // 对话流
    "get_chat_history",
    // 对话日志（只读）：手机页与桌面用同一条只读日志的时间线。
    "chat_journal_snapshot",
    "chat_journal_since",
    "get_subagent_transcript",
    // 子任务面板的 token 与最初委派的说明（只读侧车）：不放行时手机上续上的子代理名字退回消息正文。
    "probe_subagent_states",
    "refresh_session_model",
    "refresh_session_todos",
    // 托管 PTY（发送/打断/答题都经 write_managed_terminal 的按键序列）
    "managed_terminal_snapshot",
    "managed_terminal_grid",
    "managed_terminal_screen",
    "managed_terminal_frame",
    "managed_terminal_painted",
    "managed_terminal_binding",
    "managed_terminal_pending_launch",
    "write_managed_terminal",
    "resize_managed_terminal",
    // 手机打开 CLI 会话时让终端按手机宽度排版，期间挡住电脑的 resize（managed_terminal.rs RemoteFits）。
    "fit_remote_terminal",
    "start_managed_terminal",
    "takeover_managed_terminal",
    // 结束会话：只杀本会话进程树（模块头注释记录了放行理由）。
    "stop_managed_terminal",
    "attach_background_session",
    "send_background_prompt",
    // 对话界面会话（没有终端）：发消息、中断、结束 /「在终端继续」、恢复、/clear。
    "send_acp_prompt",
    "cancel_acp_turn",
    "stop_chat_task",
    "undo_chat_turn",
    "continue_chat_turn",
    "takeover_chat_session",
    "stop_acp_session",
    // 子任务：看列表和记录、答复、暂停、停止、验收（2026-12-24 用户决定，收口见模块头「例外」一节）。
    "delegation_tasks",
    "delegation_history",
    "delegation_session_links",
    "delegation_act",
    "reopen_chat_session",
    // 目录已删的会话搬到原项目主目录接着聊（只复制会话记录、改库里的目录，不删任何东西）。
    "continue_in_origin",
    "continue_in_chat",
    // 反方向「在终端中继续」：和 continue_in_chat 同类，只收本会话的对话进程、在托管终端里恢复同一会话。
    "continue_in_terminal",
    "clear_chat_context",
    "fork_chat_session",
    "session_launch_selections",
    "set_session_launch_selection",
    // 审批/交互提问
    "pending_interaction",
    "awaiting_interaction_sessions",
    "register_approval_consumer",
    "unregister_approval_consumer",
    "resolve_pending_approval",
    "respond_runtime_request",
    "dismiss_interactive_question",
    // 附件（落盘到 %TEMP%/meowo-paste，路径由后端生成）
    "save_pasted_attachment",
    // 正文 Markdown 图片：本地路径复制进 ~/.meowo/images/local、网络图由桌面端下载进 web/，
    // 回的是图片目录里的路径，手机再经 /file 读。只收真图（按文件头判定）；本地路径只在
    // sessionId 那个会话的目录、后端推导的当前 Agent 会话产物目录或图片目录内解析，越界一律
    // forbidden（chat_images::resolve_bridged）。
    "resolve_chat_image",
    // 尚未交给 CLI 的持久队列；领取是原子的，桌面与手机不能同时投递同一条。
    "prompt_queue_list",
    "prompt_queue_enqueue",
    "prompt_queue_edit",
    "prompt_queue_cancel",
    "prompt_queue_claim",
    "prompt_queue_claim_batch",
    "prompt_queue_dispatch_chat",
    "prompt_queue_finish",
    "prompt_queue_reorder",
    "prompt_queue_retry",
    "prompt_queue_release",
    "prompt_queue_orphans",
    "prompt_queue_restore_orphan",
    // 回合快照：目录和文件只能从该会话已登记的 checkpoint 反查，恢复前服务端再查忙闲。
    "checkpoint_turns",
    "checkpoint_turn_detail",
    "checkpoint_file_diff",
    "checkpoint_restore",
    "checkpoint_undo",
    // 新建会话
    "list_agents",
    // 本机 CLI 版本（只读、不联网）：新建面板判断「对话」能不能选，版本不够对话界面的那家只能 CLI（redteam-2）。
    "installed_agent_versions",
    "agent_chat_ui",
    "agent_models",
    "agent_model_catalog",
    "model_sources",
    // 只在原对话里切换，复用桌面对来源、空闲状态和目标账号的复核。密钥和复制会话仍留在本机。
    "switch_session_source",
    "switch_session_engine",
    // 会话设置（任务 20261114-tui-model-switch）：读 CLI 配置的默认值、列自定义 agent、切模型/模式。
    // 切换的值只认插件清单里的 id，宿主不把用户输入拼进 argv；运行中/有审批时前端不调。
    "agent_launch_defaults",
    "agent_dynamic_mode_choices",
    "apply_session_settings",
    "session_live_settings",
    "record_session_settings",
    "queue_session_settings",
    "queued_session_settings",
    "take_queued_session_settings",
    "cancel_queued_session_settings",
    "new_session",
    // 分叉会话（2026-11-04 用户决定放行）：与 new_session 同级——在原会话目录起一个新的托管
    // 会话，参数只有会话 id 和终端尺寸，不给路径、不给 argv。
    "fork_session",
    "check_provider_hooks",
    // 修复接入项（2026-11-11，收口见模块头「例外」一节）
    "repair_provider_hooks",
    "list_subdirectories",
    // 改动列表（只读，收口见模块头「例外」一节）
    "git_diff_summary",
    "git_changes_overview",
    "git_file_diff",
    // 「更改」面板写操作（2026-11-09 用户决定放行，收口见模块头「例外」一节）
    "git_stage",
    "git_unstage",
    "git_discard",
    "git_commit",
    // 点开折叠的未跟踪目录看其中的文件（只读，目录收口同 git_file_diff，目录条目由命令自己校验）。
    // 同目录的「加入 .gitignore」（git_ignore_dir）不放行，见拒绝名单测试。
    "git_untracked_dir_files",
    // 推送 / 开 PR / 看 CI / 合并（2026-11-10 leader 定：手机端全部放开，关卡 Q-mobile-scope-2）。收口同
    // 「更改」面板写操作：目录必须是会话目录或它的相关仓库。推送走后台任务（手机 RPC 等不了首推的
    // 几十秒），同步的 git_push 不放行。合并的「二次确认、CI 不全绿禁用」在界面上，后端合并前另外重判检查。
    "git_push_start",
    // 推送被拒后的「拉取并重试」、提交缺身份时就地设置、放弃后撤销（2026-11-12 walkthrough P-1/P-5）：
    // 手机上叫人去终端等于死路。收口同上面的写操作。
    "git_pull_start",
    "git_set_identity",
    "git_discard_undo",
    "git_job_status",
    "git_forge_status",
    "gh_pr_create",
    "gh_pr_merge",
    "pr_review",
    "pr_comment",
    "pr_line_comment",
    "pr_monitor_set",
    "pr_monitor_wake",
    "forge_choose_repo",
    // 侧栏会话行的 PR / CI 与改动数（UI 优化 #54）：只读，每个目录逐一过会话目录收口，不是的直接丢掉。
    "sidebar_git_badges",
    // 代码托管账号清单（只读：平台、主机、账号名、要不要重新登录；含 github.com；不含令牌与进行中的登录代码）。
    // 添加、退出、设备码登录只在桌面设置页做，见拒绝名单测试。
    "forge_accounts",
    // 输入框 `@` 补全（2026-11-04 用户决定放行）：只回文件/目录名，不读内容；目录收口同改动列表。
    "file_mention_candidates",
    // 工作区文件浏览（2026-12-07 leader 选「仅限会话与挂载目录」）：四条共用 ensure_file_root，
    // 只读会话 cwd、挂载目录、相关仓库及其子目录，实际路径仍由 fsutil::resolve_inside 限制在根内。
    "list_dir_entries",
    "read_file_text",
    "read_image_preview",
    "search_project_files",
    // 手机预览（2026-11-24 leader 关卡 B 选「远程访问开着就自动可用」）：为会话自己起的本机 dev server
    // 端口开一个代理端口，回一次性码。收口见 remote_preview.rs 模块头。
    "preview_open",
    // Lead 工作流（模块头「例外（2026-11-09）」）
    "lead_task_snapshot",
    "answer_lead_gate",
    "retry_lead_gate_delivery",
    // 手机远程更新（模块头「例外（2026-12-06）」）：无参数，只装当前通道的官方签名包。
    "remote_update_status",
    "remote_update_check",
    "remote_update_start",
    // 只读杂项
    "get_settings",
    "host_os",
    // /file 降级凭据领取:须持主 token 才调得动,回的是只够读图片目录的次级凭据。
    "file_access_token",
    // 账号载荷只有展示字段(email/plan/登录方式标签),无任何密钥;新建会话页
    // 靠它提示「当前用的是非默认账号」,不加白会静默丢提示。
    "get_accounts",
    // 手机设置里的 provider 用量：只按 provider 刷新官方配额，沿用桌面 60s 限频，不读写凭据。
    "refresh_usage",
    // 手机设置「账号与用量」（2026-11-15 leader：「手机上也能看到多个账号，以及切换」）：
    // 列账号只回展示字段（同 get_accounts，无密钥）；按账号看用量不写活跃账号缓存；切换只改
    // 设置、可逆。切完把运行中的会话重启到新账号，前端先确认——效果等同已放行的
    // stop_managed_terminal + 恢复，不新增暴露面。登录、退出、新建、删除、改名、合并仍拒。
    "list_profiles",
    "refresh_profile_usage",
    // 账号上次成功的用量：只读本地记录，无密钥，参数同 refresh_profile_usage。
    "saved_profile_usage",
    // 账号的 token 用量：只读本机会话日志汇总出的数字，无密钥、不联网。
    "profile_token_usage",
    "set_active_profile",
    "sessions_off_active_profile_count",
    "apply_active_profile_to_sessions",
];

/// server 运行态。独立 `app.manage`（不进 AppState：那是命令数据面的托管，这里是
/// 网络面生命周期，改动面越小越好）。
#[derive(Default)]
pub(crate) struct RemoteRuntime {
    /// apply 串行锁：设置连点/启动竞态下两次 apply 交错会双起 server 或漏关旧的。
    /// tokio Mutex——临界区里要 await（bind/优雅关停）。
    apply_lock: tokio::sync::Mutex<()>,
    inner: Mutex<RuntimeInner>,
}

#[derive(Default)]
struct RuntimeInner {
    direct: Option<direct::DirectConfig>,
    mappings: std::collections::HashMap<String, direct::mapping::Active>,
    running: Option<Running>,
    /// 最近一次启动失败原因（端口被占/token 缺失…），设置页（PR4）据此显示。
    last_error: Option<String>,
}

struct Running {
    port: u16,
    /// 实际绑定的监听地址：换绑定模式（all/loopback/tailscale）要触发重启，差异比对靠它。
    bind: std::net::IpAddr,
    token: String,
    /// /file 降级凭据(见 Ctx::file_token)。每次启动新发,重启即吊销旧值。
    file_token: String,
    /// notify_one 存 permit：serve 任务尚未开始等也不会丢关停信号。
    shutdown: Arc<tokio::sync::Notify>,
}

// 与 broker 的 attach 凭据同一份实现，随 pty 下沉到 meowo-pty。
pub(crate) use meowo_pty::generate_token;

/// 惰性确保 settings 里有可用 token：已有（≥MIN_TOKEN_LEN）直接返回当前设置，否则
/// 生成一枚落盘。刻意先只读判断、缺失才走 update_settings，避免设置页每次打开都写盘。
/// 返回落盘后的完整 Settings（供 remote_access_info 一并读 enabled/port）。
fn ensure_remote_token() -> Result<crate::settings::Settings, String> {
    let existing = crate::settings::load_settings();
    if existing.remote_access_token.len() >= MIN_TOKEN_LEN {
        return Ok(existing);
    }
    crate::settings::update_settings(|s| {
        if s.remote_access_token.len() < MIN_TOKEN_LEN {
            s.remote_access_token = generate_token()?;
        }
        Ok(s.clone())
    })
}

/// 候选地址归类：桌面端无从知道手机在哪个网，只能把每个候选「是什么、什么情况下
/// 能通」标清楚交给用户选。只认得清的两类——Tailscale CGNAT（100.64.0.0/10，手机装
/// Tailscale 即任何网络可达）与 RFC1918 局域网段（须同一 Wi-Fi）。其余一律丢弃：
/// TUN 代理的假地址（198.18/15 等）、link-local、回环、公网——给一个「可能通」的
/// 地址让用户瞎试，不如没有。
fn classify_ip(ip: std::net::IpAddr) -> Option<&'static str> {
    let std::net::IpAddr::V4(v4) = ip else {
        return None;
    };
    let o = v4.octets();
    if o[0] == 100 && (64..128).contains(&o[1]) {
        return Some("tailscale");
    }
    if v4.is_private() {
        return Some("lan");
    }
    None
}

/// UDP 路由探针（零依赖）：`connect` 只让内核按路由表选出口网卡、不实际发包，
/// 再读 `local_addr` 拿本机在该网卡上的地址。local_ips 与 tailscale_ipv4 共用。
fn route_probe_ip(probe: &str) -> Option<std::net::IpAddr> {
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect(probe).ok()?;
    sock.local_addr().ok().map(|a| a.ip())
}

/// 本机 Tailscale IPv4（100.64.0.0/10），tailscale 绑定模式的探测。不枚举网卡、不 spawn
/// `tailscale ip -4`（CLI 不一定在 PATH，还多一个进程依赖）：Tailscale 接管 100.64/10 的
/// 路由，CGNAT 探针的 local_addr 即 tailnet 地址；没装 Tailscale 时探针按默认路由回
/// 局域网地址，classify_ip 兜住判 None。Windows 上 Tailscale 是 Wintun 接口，路由表行为一致。
fn tailscale_ipv4() -> Option<std::net::IpAddr> {
    let ip = route_probe_ip("100.100.100.100:80")?;
    (classify_ip(ip) == Some("tailscale")).then_some(ip)
}

/// 绑定模式 → 实际监听地址。纯函数（探测结果由调用方注入）便于单测。
/// tailscale 模式找不到地址是 Err——调用方拒绝启动，绝不静默回退 0.0.0.0：
/// 用户显式收窄过的暴露面，不能因 Tailscale 掉线悄悄放大回全网卡。
/// 未知值按 all 处理：旧版没有此字段，行为就是 0.0.0.0（手改 settings.json 塞错值同理）。
fn resolve_bind_addr(
    mode: &str,
    tailscale_ip: Option<std::net::IpAddr>,
) -> Result<std::net::IpAddr, String> {
    match mode {
        "loopback" => Ok(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)),
        "tailscale" => tailscale_ip.ok_or_else(|| {
            "未找到 Tailscale 接口（100.x 地址），远程访问未启动——请确认 Tailscale 已登录，或改用其他绑定模式".to_string()
        }),
        _ => Ok(std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED)),
    }
}

/// 可达地址枚举：`100.100.100.100`（Tailscale 的 CGNAT 探针）取 tailnet 出口，
/// `8.8.8.8` 取默认网卡出口。Tailscale 探测在前：有 tailnet 时它是唯一不挑手机所在
/// 网络的地址，列表首位即前端默认选中项。
/// 归类失败（如 TUN 假地址）逐个丢弃，全空则设置页回退提示手输 IP。
fn local_ips() -> Vec<IpCandidate> {
    let mut out: Vec<IpCandidate> = Vec::new();
    for probe in ["100.100.100.100:80", "8.8.8.8:80"] {
        let Some(ip) = route_probe_ip(probe) else {
            continue;
        };
        // 没装 Tailscale 时 CGNAT 探针照样按默认路由回局域网地址——归类兜住，去重兜住。
        let Some(kind) = classify_ip(ip) else {
            continue;
        };
        let ip = ip.to_string();
        if !out.iter().any(|c| c.ip == ip) {
            out.push(IpCandidate { ip, kind });
        }
    }
    out
}

/// 手机推送里「点开回到会话」链接用的地址：候选首位（Tailscale 优先，与设置页二维码默认
/// 选中项一致）。只绑本机时手机根本连不上，不给链接。
pub(crate) fn preferred_ip(bind: &str) -> Option<String> {
    if bind == "loopback" {
        return None;
    }
    local_ips().into_iter().next().map(|candidate| candidate.ip)
}

/// 单个可达地址候选。`kind`（"tailscale" / "lan"）供前端标注可达条件——地址本身
/// 说明不了「手机在什么情况下连得上」，标签才说明得了。
#[derive(serde::Serialize)]
pub(crate) struct IpCandidate {
    ip: String,
    kind: &'static str,
}

/// 设置页配对信息（**桌面专用命令，不进 /rpc 白名单**——token 只在宿主机取得）。
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteAccessInfo {
    direct: Option<direct::DirectConfig>,
    enabled: bool,
    port: u32,
    /// 惰性生成并持久化的 token；二维码 URL = `http://<ip>:<port>/#token=<token>`。
    token: String,
    /// 归类后的可达地址候选，Tailscale 优先（可能为空，前端回退手输）。
    ips: Vec<IpCandidate>,
    /// 最近一次启动失败原因（端口被占等），供设置页红字提示。
    last_error: Option<String>,
    /// 本实例**实际监听**的端口（server 在跑时）；未运行为 None。与 `port`（settings
    /// 配置值）可能分叉：多实例共享 settings.json，另一实例改端口写盘后本实例的
    /// listener 不会跟随——QR/提示必须按真实监听生成，否则指向别的实例的 server。
    bound_port: Option<u16>,
}

/// 设置页调用：惰性生成 token 落盘，返回开关/端口/可达 IP/最近启动错误。
/// 只登记进 `generate_handler`（桌面 invoke），绝不进 `BRIDGED_COMMANDS`——远端不该
/// 能读到 token 本身（它就是进门的凭据）。
#[tauri::command]
pub(crate) async fn remote_access_info(app: tauri::AppHandle) -> Result<RemoteAccessInfo, String> {
    // token 惰性生成 + settings 读取 + IP 探测都可能触碰文件/网卡,挪进 blocking 池。
    let (settings, ips) = tauri::async_runtime::spawn_blocking(|| -> Result<_, String> {
        let settings = ensure_remote_token()?;
        let ips = local_ips();
        Ok((settings, ips))
    })
    .await
    .map_err(|e| e.to_string())??;
    let (last_error, bound_port, direct) = {
        let runtime = app.state::<RemoteRuntime>();
        let inner = runtime.inner.lock().unwrap_or_else(|e| e.into_inner());
        (
            inner.last_error.clone(),
            inner.running.as_ref().map(|r| r.port),
            inner.direct.clone(),
        )
    };
    Ok(RemoteAccessInfo {
        direct,
        enabled: settings.remote_access_enabled,
        port: settings.remote_access_port,
        token: settings.remote_access_token,
        ips,
        last_error,
        bound_port,
    })
}

/// /rpc get_settings 的出口消毒:token 不回显给远端。调用方虽已持 token 过了鉴权,
/// 但「token 只在宿主机取得」是审计线——回显会让未来的 token 轮换在换发瞬间被旧
/// 凭据读走新值。纯函数,便于单测钉住这条安全语义。
fn strip_remote_token(mut s: crate::settings::Settings) -> crate::settings::Settings {
    s.remote_access_token = String::new();
    s.remote_direct_relay = String::new();
    // 代理地址可带 user:pass@,一并脱敏。持 token 者本就能执行命令,这不构成提权;但把
    // 「令牌泄露」的后果从「能操作这台机器」扩大到「顺手拿走一份可离线复用的代理凭据」
    // 是另一回事,与上面那条出口消毒的审计线也不一致。host/port 保留,远端仍看得出配了什么。
    s.proxy.url = crate::proxy::redact_credentials(&s.proxy.url).into_owned();
    for rule in s.proxy.per_agent.values_mut() {
        rule.url = crate::proxy::redact_credentials(&rule.url).into_owned();
    }
    s
}

/// 远程新建会话的目录浏览（只回目录名，不读文件内容）。远端持 token 者本就能以
/// 任意 cwd 起会话（new_session 在白名单），列目录不扩大能力面。
///
/// 已知取舍(自审 M7):这确实给了持 token 者「枚举整机目录名」的读信息面,与工作区文件读取的
/// 严格 scope 不同调。判定:配对 token 的信任模型本就是「设备主人」(它能发消息、起会话、批审批),
/// 目录名相对这些能力不是更高密级；文件**内容**仍只允许图片目录或经 Workspace 授权的会话/挂载目录。
/// 若未来引入低权限分享 token,此命令须随之分级。
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DirListing {
    /// 当前目录（规范化绝对路径）；列磁盘根时为空串。
    path: String,
    /// 上一级路径。磁盘根的上一级用空串表示「磁盘列表」；已在磁盘列表时为 None。
    parent: Option<String>,
    dirs: Vec<DirChild>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DirChild {
    name: String,
    path: String,
}

/// 仅经 /rpc 桥接调用（桌面有系统目录对话框，不需要它），故不做 #[tauri::command]。
pub(crate) async fn list_subdirectories(path: Option<String>) -> Result<DirListing, String> {
    tauri::async_runtime::spawn_blocking(move || list_subdirectories_sync(path.as_deref()))
        .await
        .map_err(|e| e.to_string())?
}

/// 顶层入口：Windows 枚举实际存在的盘符，类 Unix 只有 `/`。
fn filesystem_roots() -> Vec<PathBuf> {
    if cfg!(windows) {
        (b'A'..=b'Z')
            .map(|c| PathBuf::from(format!("{}:\\", c as char)))
            .filter(|p| p.is_dir())
            .collect()
    } else {
        vec![PathBuf::from("/")]
    }
}

fn list_subdirectories_sync(path: Option<&str>) -> Result<DirListing, String> {
    let raw = path.map(str::trim).filter(|p| !p.is_empty());
    let Some(raw) = raw else {
        let dirs = filesystem_roots()
            .into_iter()
            .map(|p| DirChild {
                name: p.display().to_string(),
                path: p.display().to_string(),
            })
            .collect();
        return Ok(DirListing {
            path: String::new(),
            parent: None,
            dirs,
        });
    };
    // 「~」= 用户主目录：手机上新建工作区加文件夹时从这里起步，不从磁盘根一级级点
    // （2026-12-06 用户：「不要默认从 C 盘根目录，而是用户目录」）。手机不知道电脑的主目录在哪，由这里展开。
    let home;
    let raw = if raw == "~" {
        home = meowo_agent::home_dir().ok_or_else(|| "目录不存在或不可读".to_string())?;
        home.to_str().unwrap_or(raw)
    } else {
        raw
    };
    // dunce 而非 std::fs::canonicalize：后者在 Windows 回 \\?\ 前缀路径，
    // 展示难看，回填成 cwd 后部分 agent 也不认。
    let dir = dunce::canonicalize(raw).map_err(|_| "目录不存在或不可读".to_string())?;
    if !dir.is_dir() {
        return Err("不是目录".to_string());
    }
    let mut dirs = Vec::new();
    for ent in std::fs::read_dir(&dir)
        .map_err(|_| "目录不可读".to_string())?
        .flatten()
    {
        // file_type 不追符号链接：目录软链下钻可能成环，跳过（手输路径仍可进）。
        if !ent.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            continue;
        }
        let name = ent.file_name().to_string_lossy().into_owned();
        // 隐藏目录多为工具内部产物，浏览列表里是噪音；手输路径仍可进入。
        if name.starts_with('.') {
            continue;
        }
        dirs.push(DirChild {
            path: ent.path().display().to_string(),
            name,
        });
    }
    dirs.sort_by_key(|d| d.name.to_lowercase());
    // 防超大目录打爆载荷；远超一屏的列表本也没法浏览，靠手输缩小范围。
    dirs.truncate(500);
    let parent = dir
        .parent()
        .map(|p| p.display().to_string())
        .or(Some(String::new()));
    Ok(DirListing {
        path: dir.display().to_string(),
        parent,
        dirs,
    })
}

/// 设置页「重新生成令牌」（**桌面专用命令，不进 /rpc 白名单**——远端不许自己续命）。
/// 换发即吊销：apply 比对 token 差异会重启 server，所有已配对手机 401 回配对页。
#[tauri::command]
pub(crate) async fn regenerate_remote_token(app: tauri::AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(|| {
        crate::settings::update_settings(|s| {
            s.remote_access_token = generate_token()?;
            Ok(())
        })
    })
    .await
    .map_err(|e| e.to_string())??;
    apply(&app);
    Ok(())
}

/// 常量时间比较（逐字节 |= 异或）。长度不同直接 false——token 长度本就是公开信息
/// （generate_token 恒 64 字符），不构成泄露。
/// 预览代理（remote_preview.rs）校验 cookie 用同一个常量时间比较。
pub(crate) fn token_matches_pub(expected: &str, provided: &str) -> bool {
    token_matches(expected, provided)
}

/// 远程桥此刻监听的端口（没开为 None）。预览不把它当目标。
pub(crate) fn running_port() -> Option<u16> {
    match RUNNING_PORT.load(std::sync::atomic::Ordering::SeqCst) {
        0 => None,
        p => Some(p),
    }
}

static RUNNING_PORT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);

fn token_matches(expected: &str, provided: &str) -> bool {
    let (a, b) = (expected.as_bytes(), provided.as_bytes());
    if a.is_empty() || a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    diff == 0
}

/// 按当前 settings 对齐 server 状态（起/停/换端口换 token）。fire-and-forget：
/// 调用点在 setup（主线程）与 set_settings，settings 读取是文件 IO，全部挪进后台。
pub(crate) fn apply(app: &tauri::AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        // 读盘和切换放在同一把锁下，快速关开时避免较早读出的旧凭据最后生效。
        let runtime = app.state::<RemoteRuntime>();
        let _serial = runtime.apply_lock.lock().await;
        let Ok(settings) =
            tauri::async_runtime::spawn_blocking(crate::settings::load_settings).await
        else {
            return;
        };
        direct::update(&app, &settings);
        apply_with(
            &app,
            settings.remote_access_enabled,
            settings.remote_access_port,
            settings.remote_access_token,
            &settings.remote_access_bind,
        )
        .await;
    });
}

async fn apply_with(
    app: &tauri::AppHandle,
    enabled: bool,
    port: u32,
    token: String,
    bind_mode: &str,
) {
    let runtime = app.state::<RemoteRuntime>();

    let set_error = |error: Option<String>| {
        let mut inner = runtime.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.last_error = error;
    };

    // 绑定地址解析在锁外做（tailscale 模式有一次 UDP 路由探测，见 tailscale_ipv4）。
    // 找不到 Tailscale 接口是硬错误：停掉旧 server、报错拒绝启动——静默回退 0.0.0.0
    // 会把用户显式收窄的暴露面悄悄放大回全网卡明文。
    let bind_addr = if enabled {
        let probe = if bind_mode == "tailscale" {
            tailscale_ipv4()
        } else {
            None
        };
        match resolve_bind_addr(bind_mode, probe) {
            Ok(a) => a,
            Err(e) => {
                let to_stop = {
                    let mut inner = runtime.inner.lock().unwrap_or_else(|e| e.into_inner());
                    inner.running.take()
                };
                if let Some(running) = to_stop {
                    running.shutdown.notify_one();
                    RUNNING_PORT.store(0, std::sync::atomic::Ordering::SeqCst);
                    crate::remote_preview::bridge_stopped();
                }
                set_error(Some(e));
                return;
            }
        }
    } else {
        // 占位值，disabled 分支不会用到。
        std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED)
    };

    // 临界区不跨 await：先在锁内比对并摘下旧 server，再在锁外发关停信号。
    let to_stop = {
        let mut inner = runtime.inner.lock().unwrap_or_else(|e| e.into_inner());
        let unchanged = matches!(
            &inner.running,
            Some(r) if enabled && u32::from(r.port) == port && r.token == token && r.bind == bind_addr
        );
        if unchanged {
            inner.last_error = None;
            return;
        }
        inner.running.take()
    };
    if let Some(running) = to_stop {
        running.shutdown.notify_one();
        // 桥停了（关闭、改端口、换绑定、重新生成令牌都先走这里）：预览代理一起关。
        RUNNING_PORT.store(0, std::sync::atomic::Ordering::SeqCst);
        crate::remote_preview::bridge_stopped();
    }

    if !enabled {
        set_error(None);
        return;
    }
    if token.len() < MIN_TOKEN_LEN {
        set_error(Some("远程访问 token 缺失或过短，未启动".into()));
        return;
    }
    let port16 = match u16::try_from(port) {
        Ok(p) if p != 0 => p,
        _ => {
            set_error(Some(format!("端口无效：{port}")));
            return;
        }
    };

    // 重启换发(改端口/token/重新生成令牌)时,旧 server 的 shutdown 已 notify,但它的
    // listener 要等那个 detached 任务下一次 poll 才 drop——这中间同端口 bind 会
    // WSAEADDRINUSE。短退避重试几次,躲开这段交接窗口;真被别的进程占着才如实报错。
    let listener = {
        let mut attempt = 0u32;
        loop {
            match tokio::net::TcpListener::bind((bind_addr, port16)).await {
                Ok(l) => break l,
                Err(e) if attempt < 10 => {
                    attempt += 1;
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                    let _ = e;
                }
                Err(e) => {
                    // 结构化原因（模块/代码），文案由前端 errors.ts 双语映射。端口被占（最常见：
                    // dev 与安装版两个实例同开）单独一码；系统原文只在其余情形跟在后面供排查——
                    // 此前原样上屏「通常每个套接字地址只允许使用一次 (os error 10048)」（用户实拍）。
                    let reason = if e.kind() == std::io::ErrorKind::AddrInUse {
                        "remote/port_in_use".to_string()
                    } else {
                        format!("remote/bind_failed：{bind_addr}:{port16} {e}")
                    };
                    set_error(Some(reason));
                    return;
                }
            }
        }
    };
    let shutdown = Arc::new(tokio::sync::Notify::new());
    // /file 降级凭据:RNG 不可用就直接不启动(与主 token 同一严格标准——静默退化成
    // 「file_token 恒空串」会让空 token 匹配逻辑埋雷)。
    let file_token = match generate_token() {
        Ok(t) => t,
        Err(e) => {
            set_error(Some(format!("生成图片凭据失败：{e}")));
            return;
        }
    };
    let router = build_router(app.clone(), token.clone(), file_token.clone());
    {
        let mut inner = runtime.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.running = Some(Running {
            port: port16,
            bind: bind_addr,
            token,
            file_token,
            shutdown: shutdown.clone(),
        });
        inner.last_error = None;
    }
    RUNNING_PORT.store(port16, std::sync::atomic::Ordering::SeqCst);
    crate::remote_preview::bridge_started(bind_addr);
    if bind_addr.is_unspecified() {
        eprintln!(
            "[remote] 远程访问已启动：{bind_addr}:{port16}（全网卡明文 HTTP：token、聊天与按键内容对同网设备可见，不可信网络请改用 Tailscale/loopback 绑定）"
        );
    } else {
        eprintln!("[remote] 远程访问已启动：{bind_addr}:{port16}");
    }
    tauri::async_runtime::spawn(async move {
        let result = axum::serve(listener, router)
            .with_graceful_shutdown(async move { shutdown.notified().await })
            .await;
        if let Err(e) = result {
            eprintln!("[remote] server 异常退出：{e}");
        }
    });
}

#[derive(Clone)]
struct Ctx {
    app: tauri::AppHandle,
    token: Arc<str>,
    /// /file 专用降级凭据(每次 server 启动随机新发,经 /rpc file_access_token 领取):
    /// <img src> 的 query 里不再携带主 token——它泄露(devtools/长按开新页/截图)只丢
    /// 「读两个图片目录」的能力,不丢 /rpc 全量能力。主 token 在 /file 上仍被接受
    /// (领取前的首屏图片经它回退加载)。
    file_token: Arc<str>,
}

fn build_router(app: tauri::AppHandle, token: String, file_token: String) -> Router {
    let ctx = Ctx {
        app,
        token: token.into(),
        file_token: file_token.into(),
    };
    // /rpc 的 token 门用 route_layer 前置到 body 提取之前:未鉴权请求在读 body 前就被
    // 401 掐掉,堵住「48MB body 在鉴权前就 buffer 进内存」的预鉴权内存耗尽面(0.0.0.0
    // 上任何同网设备可打)。route_layer 只作用于本 Router 的已定义路由,不波及 /file
    // (query token)与静态资源。
    let rpc = Router::new()
        .route("/rpc/{command}", post(rpc_handler))
        .route_layer(axum::middleware::from_fn_with_state(
            ctx.clone(),
            require_token,
        ));
    let views = view_router(ViewState {
        token: ctx.token.clone(),
        file_token: ctx.file_token.clone(),
        root: crate::chat_views::views_root(),
    });
    Router::new()
        .merge(rpc)
        .merge(views)
        .route("/file", get(file_handler))
        .route("/download", get(download_handler))
        .fallback(get(static_handler))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .with_state(ctx)
}

/// /rpc 前置鉴权:只看 header,不碰 body。放行才让 handler 去提取 body。
async fn require_token(
    State(ctx): State<Ctx>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let provided = req
        .headers()
        .get("x-meowo-token")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !token_matches(&ctx.token, provided) {
        return err_status(StatusCode::UNAUTHORIZED, "remote/unauthorized");
    }
    next.run(req).await
}

/// invoke 语义对齐：Ok → 200 + JSON 值；Err(String) → 400 + JSON 字符串（前端
/// transport 据此 reject，错误串走既有 formatBackendError 链路）。
///
/// 7M-7：桥自身产生的错误（鉴权/未知命令/参数不合法/未就绪）改用 `remote/<code>`
/// 结构化 reason——它们此前是裸中文串，英文界面下直接漏中文，也进不了 errors.ts 的
/// 映射表。业务命令自己的 Err 原样透传，仍走各自的 sentinel。
fn reply<T: serde::Serialize>(result: Result<T, String>) -> Response {
    match result {
        Ok(v) => (StatusCode::OK, Json(v)).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(e)).into_response(),
    }
}

fn reply_ok<T: serde::Serialize>(v: T) -> Response {
    reply(Ok(v))
}

fn err_status(status: StatusCode, message: &str) -> Response {
    (status, Json(message.to_string())).into_response()
}

/// body 反序列化为该命令的参数结构体。空 body 按 `{}`（无参命令前端传 undefined）。
/// 错误返回消息串（响应由调用宏构造，避免 Err 侧背整个 Response——clippy result_large_err）。
fn parse<T: serde::de::DeserializeOwned>(body: &[u8]) -> Result<T, String> {
    let raw: &[u8] = if body.is_empty() { b"{}" } else { body };
    serde_json::from_slice(raw).map_err(|e| format!("remote/bad_args：{e}"))
}

async fn rpc_handler(
    State(ctx): State<Ctx>,
    Path(command): Path<String>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let provided = headers
        .get("x-meowo-token")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !token_matches(&ctx.token, provided) {
        return err_status(StatusCode::UNAUTHORIZED, "remote/unauthorized");
    }
    if !BRIDGED_COMMANDS.contains(&command.as_str()) {
        // 未放行与不存在同响应，不区分——不给探测面。
        return err_status(StatusCode::NOT_FOUND, "remote/unknown_command");
    }
    // 手机预览要知道手机是经哪个本机地址进来的（局域网 / Tailscale），代理开在同一个地址上。
    let host = headers.get(axum::http::header::HOST).and_then(|v| v.to_str().ok()).map(str::to_string);
    let resp = REQUEST_HOST.scope(host, dispatch(&ctx.app, &command, &body)).await;
    gzip_if_accepted(resp, &headers).await
}

/// 小于这个字节数的响应不压：压缩省下的抵不过头部和 CPU。
const GZIP_MIN_BYTES: usize = 1024;

/// 浏览器声明收 gzip 时压缩 /rpc 响应（fetch 自动解压，前端不用改）。手机上会话历史、列表这些 JSON
/// 原样走网络：2026-12-06 实测打开一个对话会话首读 11MB、会话列表每 3 秒 95KB，未压缩（用户：「远程的时候
/// 手机页面特别卡」）。JSON 压后约剩十分之一。压缩放 spawn_blocking，大响应不卡 async 线程。
async fn gzip_if_accepted(resp: Response, req_headers: &HeaderMap) -> Response {
    use axum::http::header::{ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_LENGTH, VARY};
    let accepts = req_headers
        .get(ACCEPT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(',').any(|e| e.split(';').next().is_some_and(|name| name.trim().eq_ignore_ascii_case("gzip"))));
    if !accepts || resp.headers().contains_key(CONTENT_ENCODING) {
        return resp;
    }
    let (mut parts, body) = resp.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, usize::MAX).await else {
        return err_status(StatusCode::INTERNAL_SERVER_ERROR, "remote/body_read");
    };
    if bytes.len() < GZIP_MIN_BYTES {
        return Response::from_parts(parts, axum::body::Body::from(bytes));
    }
    let raw = bytes.clone();
    let packed = tauri::async_runtime::spawn_blocking(move || {
        use std::io::Write;
        let mut enc = flate2::write::GzEncoder::new(Vec::with_capacity(raw.len() / 6), flate2::Compression::fast());
        enc.write_all(&raw).and_then(|()| enc.finish())
    })
    .await;
    match packed {
        Ok(Ok(gz)) => {
            parts.headers.insert(CONTENT_ENCODING, HeaderValue::from_static("gzip"));
            parts.headers.remove(CONTENT_LENGTH);
            parts.headers.append(VARY, HeaderValue::from_static("accept-encoding"));
            Response::from_parts(parts, axum::body::Body::from(gz))
        }
        // 压缩失败就原样发，不因此丢响应。
        _ => Response::from_parts(parts, axum::body::Body::from(bytes)),
    }
}

tokio::task_local! {
    /// 本次 /rpc 请求的 Host 头（只给 preview_open 用；dispatch 的其余分支不看它）。
    pub(crate) static REQUEST_HOST: Option<String>;
}

// 各臂参数结构体住在 meowo_protocol::bridge（camelCase + deny_unknown_fields 由那边的
// bridged_args! 宏统一强制），ts-rs 从同一份定义导出 TS 类型，api.ts 的 invoke 传参用
// `satisfies` 对齐——多键、少键在 tsc 就红，不再等手机端 400（2026-08-31 extraDirs 事故）。
use meowo_protocol::bridge::*;

/// git 命令的目录收口（单文件 diff 与写操作共用）：带 sessionCwd 时，它必须是会话目录、cwd 必须是
/// 它的相关仓库；不带就是老规矩，cwd 本身得是会话目录。
async fn ensure_git_repo_dir(
    app: &tauri::AppHandle,
    cwd: &str,
    session_cwd: Option<&str>,
) -> Result<(), String> {
    match session_cwd {
        Some(session_cwd) => {
            ensure_session_dir(app, session_cwd).await?;
            let (s, c) = (session_cwd.to_string(), cwd.to_string());
            tauri::async_runtime::spawn_blocking(move || related_repo_gate(&s, &c))
                .await
                .map_err(|e| e.to_string())?
        }
        None => ensure_session_dir(app, cwd).await,
    }
}

/// cwd 是不是 session_cwd 的相关仓库（不查库的那一半，单测直接钉）。
fn related_repo_gate(session_cwd: &str, cwd: &str) -> Result<(), String> {
    if crate::git::is_related_root(session_cwd, cwd) {
        Ok(())
    } else {
        Err("remote/not_session_dir".into())
    }
}

/// 单文件 diff 的路径必须逐字在当前清单里。只按工作区状态判断未跟踪，避免把冲突的 U 算进去。
fn changed_file_listed(
    files: &[meowo_protocol::ipc::GitChangedFileDto], path: &str, untracked: bool,
) -> bool {
    files.iter().any(|f| f.path == path && (!untracked || f.worktree_status.as_deref() == Some("U")))
}

/// git 只读命令的目录收口：只认会话自己的工作目录 / 附加目录（理由见模块头「例外」）。
async fn ensure_session_dir<R: tauri::Runtime>(app: &tauri::AppHandle<R>, dir: &str) -> Result<(), String> {
    let db_path = app.state::<crate::AppState>().db_path.clone();
    let dir = dir.to_string();
    let known = tauri::async_runtime::spawn_blocking(move || {
        crate::open_store(&db_path)?
            .is_session_dir(&dir)
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())??;
    if known {
        Ok(())
    } else {
        Err("remote/not_session_dir".into())
    }
}

/// 文件浏览共用这一道根目录授权；返回的规范化路径才交给实际读盘实现。
async fn ensure_file_root<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    cwd: &str,
    session_cwd: Option<&str>,
) -> Result<String, String> {
    let session = session_cwd.unwrap_or(cwd).to_string();
    ensure_session_dir(app, &session).await?;
    let requested = cwd.to_string();
    let workspace_root = app.state::<crate::AppState>().db_path.with_file_name(meowo_protocol::workspace::ROOT_DIR);
    tauri::async_runtime::spawn_blocking(move || {
        // 相关仓库与手机「更改」页同一份清单（git::related_roots）：worktree、子仓库在「文件」里也能切过去。
        // 先用短缓存（每读一个文件都要授权一次）；缓存结果不放行时再现算一次，刚建的 worktree 不被旧缓存挡住。
        let authorize = |fresh: bool| {
            crate::workspace::authorize_file_root_at(&workspace_root, &session, &requested, || {
                crate::git::related_roots_cached(&session, fresh)
            })
        };
        authorize(false)
            .or_else(|_| authorize(true))
            .map(|root| root.to_string_lossy().into_owned())
    })
    .await
    .map_err(|error| error.to_string())?
}

/// 白名单命令 → 各 command 函数本体。参数结构体见上方模块级定义（camelCase +
/// deny_unknown_fields），与 api.ts 的 invoke 传参逐名对齐。
async fn dispatch(app: &tauri::AppHandle, command: &str, body: &[u8]) -> Response {
    if let Some(response) = dispatch_workspace_file(app, command, body).await {
        return response;
    }
    macro_rules! args {
        ($t:ty) => {
            match parse::<$t>(body) {
                Ok(v) => v,
                Err(message) => return err_status(StatusCode::BAD_REQUEST, &message),
            }
        };
    }

    let state = app.state::<crate::AppState>();
    match command {
        "get_live_sessions_page" => {
            let a = args!(GetLiveSessionsPageArgs);
            reply(
                crate::session_query::get_live_sessions_page(
                    state,
                    a.filter,
                    a.search,
                    a.cwd,
                    a.before_last_event_at,
                    a.before_id,
                    a.limit,
                    a.include_foreign,
                    a.include_pending,
                    a.order,
                    a.include_external,
                )
                .await,
            )
        }
        "get_live_sessions_counts" => {
            reply(crate::session_query::get_live_sessions_counts(app.clone()).await)
        }
        "workspace_list" => reply(crate::workspace::workspace_list().await),
        "workspace_create" => {
            let a = args!(WorkspaceCreateArgs);
            reply(crate::workspace::workspace_create(app.clone(), a.name, a.dirs).await)
        }
        "workspace_update" => {
            let a = args!(WorkspaceUpdateArgs);
            reply(crate::workspace::workspace_update(app.clone(), a.hub, a.name, a.dirs).await)
        }
        "item_list" => {
            let a = args!(ItemListArgs);
            reply(crate::items::item_list(a.workspace_cwd, a.include_done).await)
        }
        "item_get" => {
            let a = args!(ItemIdArgs);
            reply(crate::items::item_get(a.id).await)
        }
        "item_create" => {
            let a = args!(ItemCreateArgs);
            reply(
                crate::items::item_create(
                    app.clone(),
                    a.workspace_cwd,
                    a.title,
                    a.note,
                    a.attachments,
                )
                .await,
            )
        }
        "item_update" => {
            let a = args!(ItemUpdateArgs);
            reply(
                crate::items::item_update(
                    app.clone(),
                    a.id,
                    a.title,
                    a.note,
                    a.plan,
                    a.conclusion,
                    a.attachments,
                )
                .await,
            )
        }
        "item_set_done" => {
            let a = args!(ItemSetDoneArgs);
            reply(crate::items::item_set_done(app.clone(), a.id, a.done, a.conclusion).await)
        }
        "item_delete" => {
            let a = args!(ItemIdArgs);
            reply(crate::items::item_delete(app.clone(), a.id).await)
        }
        "item_link_session" => {
            let a = args!(ItemLinkSessionArgs);
            reply(
                crate::items::item_link_session(
                    app.clone(),
                    a.item_id,
                    a.session_id,
                    a.role,
                    a.summary,
                )
                .await,
            )
        }
        "item_set_ledger_status" => {
            let a = args!(ItemLedgerStatusArgs);
            reply(
                crate::items::item_set_ledger_status(
                    app.clone(),
                    a.item_id,
                    a.entry_id,
                    a.status,
                    a.note,
                )
                .await,
            )
        }
        "item_split_ledger" => {
            let a = args!(ItemSplitLedgerArgs);
            reply(crate::items::item_split_ledger(app.clone(), a.item_id, a.entry_id).await)
        }
        "item_merge" => {
            let a = args!(ItemMergeArgs);
            reply(crate::items::item_merge(app.clone(), a.target_id, a.source_id).await)
        }
        "item_save_image" => {
            let a = args!(ItemSaveImageArgs);
            reply(crate::items::item_save_image(a.name, a.base64).await)
        }
        "get_session_lineage" => {
            let a = args!(SessionArg);
            reply(crate::handoff::get_session_lineage(state, a.session_id).await)
        }
        "search_chat_transcripts" => {
            let a = args!(SearchChatTranscriptsArgs);
            reply(
                crate::chat_search::search_chat_transcripts(state, a.query, a.filter).await,
            )
        }
        "recent_cwds" => {
            let a = args!(RecentCwdsArgs);
            reply(crate::session_query::recent_cwds(state, a.limit, a.include_hidden).await)
        }
        "hide_workspace" => {
            let a = args!(HideWorkspaceArgs);
            // 只许移除会话用过的目录（与 git 只读命令同一道收口），手机端不能往设置里写任意串。
            if let Err(e) = ensure_session_dir(app, &a.cwd).await {
                return reply::<()>(Err(e));
            }
            reply(crate::session_query::hide_workspace(a.cwd, a.restore).await)
        }
        "pin_workspace" => {
            let a = args!(PinWorkspaceArgs);
            // 同 hide_workspace：只许固定会话用过的目录，手机端不能往设置里写任意串。
            if let Err(e) = ensure_session_dir(app, &a.cwd).await {
                return reply::<()>(Err(e));
            }
            reply(crate::session_query::pin_workspace(app.clone(), a.cwd, a.pinned).await)
        }
        "get_session_admin_page" => {
            let a = args!(GetSessionAdminPageArgs);
            reply(
                crate::session_query::get_session_admin_page(
                    state,
                    a.workspaces,
                    a.status,
                    a.updated_before_days,
                    a.page,
                    a.page_size,
                )
                .await,
            )
        }
        "git_diff_summary" => {
            let a = args!(GitDiffSummaryArgs);
            if let Err(e) = ensure_session_dir(app, &a.cwd).await {
                return reply::<()>(Err(e));
            }
            reply(crate::git::git_diff_summary(a.cwd).await)
        }
        "sidebar_git_badges" => {
            let a = args!(SidebarGitBadgesArgs);
            // 收口同 git_diff_summary：只算会话目录。不是的丢掉而不是整批拒绝——侧栏里一条旧会话
            // 的目录对不上，不该让其他行的状态点全没了。
            let mut cwds = Vec::new();
            for cwd in a.cwds {
                if ensure_session_dir(app, &cwd).await.is_ok() {
                    cwds.push(cwd);
                }
            }
            reply(crate::forge::sidebar_git_badges_for(cwds, true).await)
        }
        "lead_task_snapshot" => {
            let a = args!(LeadTaskSnapshotArgs);
            if let Err(e) = ensure_session_dir(app, &a.cwd).await {
                return reply::<()>(Err(e));
            }
            reply(crate::lead::lead_task_snapshot(a.cwd, a.session).await)
        }
        "retry_lead_gate_delivery" => {
            let a = args!(RetryLeadGateDeliveryArgs);
            if let Err(e) = ensure_session_dir(app, &a.cwd).await {
                return reply::<()>(Err(e));
            }
            reply(crate::lead::retry_lead_gate_delivery(app.clone(), a.cwd, a.gate_id).await)
        }
        "answer_lead_gate" => {
            let a = args!(AnswerLeadGateArgs);
            if let Err(e) = ensure_session_dir(app, &a.cwd).await {
                return reply::<()>(Err(e));
            }
            reply(
                crate::lead::answer_lead_gate(app.clone(), a.cwd, a.gate_id, a.choice, a.note, a.version, a.answers, a.check_notes)
                    .await,
            )
        }
        "file_mention_candidates" => {
            let a = args!(FileMentionCandidatesArgs);
            if let Err(e) = ensure_session_dir(app, &a.cwd).await {
                return reply::<()>(Err(e));
            }
            reply(crate::fsutil::file_mention_candidates(a.cwd, a.query).await)
        }
        "preview_open" => {
            let a = args!(PreviewOpenArgs);
            let db_path = state.db_path.clone();
            let session_id = a.session_id;
            let pty_root = state.ptys.child_pid(session_id);
            // 设置与会话 pid 都要读盘/开库：放进阻塞池。
            let prep = tauri::async_runtime::spawn_blocking(move || {
                let enabled = crate::settings::load_settings().remote_preview_enabled;
                let store = crate::open_store(&db_path).ok();
                let stored = store
                    .as_ref()
                    .and_then(|s| s.session_pid(session_id).ok().flatten())
                    .and_then(|p| u32::try_from(p).ok());
                (enabled, stored)
            })
            .await;
            let Ok((enabled, stored)) = prep else {
                return reply::<()>(Err("preview/owner_unknown".into()));
            };
            let roots: Vec<u32> = pty_root.into_iter().chain(stored).collect();
            let owner = crate::remote_preview::Owner::Session { roots };
            let phone_host = REQUEST_HOST.try_with(|h| h.clone()).ok().flatten();
            reply(crate::remote_preview::open(a.url, owner, enabled, phone_host).await)
        }
        "fork_session" => {
            let a = args!(ForkSessionArgs);
            reply(
                crate::terminal::fork_session(app.clone(), state, a.session_id, a.cols, a.rows)
                    .await,
            )
        }
        "git_changes_overview" => {
            let a = args!(GitChangesOverviewArgs);
            if let Err(e) = ensure_session_dir(app, &a.cwd).await {
                return reply::<()>(Err(e));
            }
            let cwd = a.cwd.clone();
            let commands = a.commands.unwrap_or_default();
            let detail = a.detail;
            let result = tauri::async_runtime::spawn_blocking(move || {
                let related = crate::git::related_roots(&cwd);
                // 先把落在相关仓库之外的路径滤掉，别替远程端在无关仓库里白跑一遍 git。
                let touched: Vec<String> = a
                    .touched
                    .into_iter()
                    .filter(|path| {
                        related
                            .iter()
                            .any(|root| crate::git::path_under(path, root))
                    })
                    .collect();
                crate::git::changes_overview_detail(&cwd, &touched, &commands, detail.as_deref())
                    .map(|repos| {
                        repos
                            .into_iter()
                            .filter(|repo| {
                                related
                                    .iter()
                                    .any(|root| crate::git::same_root(root, &repo.root))
                            })
                            .collect::<Vec<_>>()
                    })
            })
            .await
            .map_err(|e| e.to_string());
            match result {
                Ok(inner) => reply(inner),
                Err(e) => reply::<()>(Err(e)),
            }
        }
        "git_file_diff" => {
            let a = args!(GitFileDiffArgs);
            if let Err(e) = ensure_git_repo_dir(app, &a.cwd, a.session_cwd.as_deref()).await {
                return reply::<()>(Err(e));
            }
            // 路径必须是这个目录此刻的改动文件：untracked 分支直接读盘，不收口就是任意文件读
            // （`../` 或绝对路径）。多跑一次 status 的代价换这道门，手机上点一个文件才一次。
            // 带 base 的看「已提交未合并」段：文件要在那份清单里，base 也得是同一个 merge-base。
            let listed = match &a.base {
                Some(base) => {
                    let (cwd, base, path) = (a.cwd.clone(), base.clone(), a.path.clone());
                    tauri::async_runtime::spawn_blocking(move || {
                        crate::git::repo_changes(&cwd, false).is_some_and(|repo| {
                            repo.base.as_deref() == Some(base.as_str())
                                && repo.committed.iter().any(|f| f.path == path)
                        })
                    })
                    .await
                    .unwrap_or(false)
                }
                None => {
                    let (cwd, path, untracked) = (a.cwd.clone(), a.path.clone(), a.untracked);
                    tauri::async_runtime::spawn_blocking(move || {
                        crate::git::diff_path_entries(&cwd, &path, untracked)
                            .is_ok_and(|files| changed_file_listed(&files, &path, untracked))
                    })
                    .await
                    .unwrap_or(false)
                }
            };
            if !listed {
                return reply::<()>(Err("remote/not_changed_file".into()));
            }
            reply(crate::git::git_file_diff(a.cwd, a.path, a.untracked, a.base, a.staged).await)
        }
        // 写操作：目录收口同 git_file_diff；路径必须在改动清单里由命令自己校验。
        "git_stage" => {
            let a = args!(GitPathsArgs);
            if let Err(e) = ensure_git_repo_dir(app, &a.cwd, a.session_cwd.as_deref()).await {
                return reply::<()>(Err(e));
            }
            reply(crate::git::git_stage(a.cwd, a.paths).await)
        }
        "git_unstage" => {
            let a = args!(GitPathsArgs);
            if let Err(e) = ensure_git_repo_dir(app, &a.cwd, a.session_cwd.as_deref()).await {
                return reply::<()>(Err(e));
            }
            reply(crate::git::git_unstage(a.cwd, a.paths).await)
        }
        "git_discard" => {
            let a = args!(GitPathsArgs);
            if let Err(e) = ensure_git_repo_dir(app, &a.cwd, a.session_cwd.as_deref()).await {
                return reply::<()>(Err(e));
            }
            reply(crate::git::git_discard(a.cwd, a.paths).await)
        }
        "git_untracked_dir_files" => {
            let a = args!(GitDirArgs);
            if let Err(e) = ensure_git_repo_dir(app, &a.cwd, a.session_cwd.as_deref()).await {
                return reply::<()>(Err(e));
            }
            reply(crate::git::git_untracked_dir_files(a.cwd, a.path).await)
        }
        "git_commit" => {
            let a = args!(GitCommitArgs);
            if let Err(e) = ensure_git_repo_dir(app, &a.cwd, a.session_cwd.as_deref()).await {
                return reply::<()>(Err(e));
            }
            reply(crate::git::git_commit(a.cwd, a.message, a.all, a.paths).await)
        }
        // 推送 / PR / 合并：目录收口同上面的写操作。
        "git_push_start" => {
            let a = args!(GitRepoArgs);
            if let Err(e) = ensure_git_repo_dir(app, &a.cwd, a.session_cwd.as_deref()).await {
                return reply::<()>(Err(e));
            }
            reply(crate::forge::git_push_start(a.cwd).await)
        }
        "git_pull_start" => {
            let a = args!(GitRepoArgs);
            if let Err(e) = ensure_git_repo_dir(app, &a.cwd, a.session_cwd.as_deref()).await {
                return reply::<()>(Err(e));
            }
            reply(crate::forge::git_pull_start(a.cwd).await)
        }
        "git_set_identity" => {
            let a = args!(GitSetIdentityArgs);
            if let Err(e) = ensure_git_repo_dir(app, &a.cwd, a.session_cwd.as_deref()).await {
                return reply::<()>(Err(e));
            }
            reply(crate::forge::git_set_identity(a.cwd, a.name, a.email).await)
        }
        "git_discard_undo" => {
            let a = args!(GitDiscardUndoArgs);
            if let Err(e) = ensure_git_repo_dir(app, &a.cwd, a.session_cwd.as_deref()).await {
                return reply::<()>(Err(e));
            }
            reply(crate::git::git_discard_undo(a.cwd, a.undo_id).await)
        }
        // 只认任务号（随机、只在本进程内有效），拿到的只是推送结果。
        "git_job_status" => {
            let a = args!(GitJobStatusArgs);
            reply(crate::forge::git_job_status(a.job_id).await)
        }
        "git_forge_status" => {
            let a = args!(GitForgeStatusArgs);
            if let Err(e) = ensure_git_repo_dir(app, &a.cwd, a.session_cwd.as_deref()).await {
                return reply::<()>(Err(e));
            }
            reply(crate::forge::git_forge_status(a.cwd, a.force).await)
        }
        "gh_pr_create" => {
            let a = args!(GhPrCreateArgs);
            if let Err(e) = ensure_git_repo_dir(app, &a.cwd, a.session_cwd.as_deref()).await {
                return reply::<()>(Err(e));
            }
            reply(crate::forge::gh_pr_create(a.cwd, a.title, a.body, a.base, a.draft).await)
        }
        "gh_pr_merge" => {
            let a = args!(GhPrMergeArgs);
            if let Err(e) = ensure_git_repo_dir(app, &a.cwd, a.session_cwd.as_deref()).await {
                return reply::<()>(Err(e));
            }
            reply(crate::forge::gh_pr_merge(a.cwd, a.number, a.method, a.expected_head_oid).await)
        }
        "pr_review" => {
            let a = args!(PrReviewArgs);
            if let Err(e) = ensure_git_repo_dir(app, &a.cwd, a.session_cwd.as_deref()).await { return reply::<()>(Err(e)); }
            reply(crate::forge::review::pr_review(state, a.cwd, a.session_id).await)
        }
        "pr_comment" => {
            let a = args!(PrCommentArgs);
            if let Err(e) = ensure_git_repo_dir(app, &a.cwd, a.session_cwd.as_deref()).await { return reply::<()>(Err(e)); }
            reply(crate::forge::review::pr_comment(a.cwd, a.number, a.body, a.review).await)
        }
        "pr_line_comment" => {
            let a = args!(PrLineCommentArgs);
            if let Err(e) = ensure_git_repo_dir(app, &a.cwd, a.session_cwd.as_deref()).await { return reply::<()>(Err(e)); }
            reply(crate::forge::review::pr_line_comment(a.cwd, a.number, a.path, a.line, a.side, a.body).await)
        }
        "pr_monitor_set" => {
            let a = args!(PrMonitorSetArgs);
            if a.enabled { if let Err(e) = ensure_git_repo_dir(app, &a.cwd, a.session_cwd.as_deref()).await { return reply::<()>(Err(e)); } }
            reply(crate::forge::review::pr_monitor_set(state, a.cwd, a.session_id, a.enabled, a.key).await)
        }
        "pr_monitor_wake" => {
            let a = args!(PrMonitorWakeArgs);
            reply(crate::forge::review::pr_monitor_wake(app.clone(), state, a.session_id, a.monitor_key, a.event_id).await)
        }
        "forge_choose_repo" => {
            let a = args!(ForgeChooseRepoArgs);
            if let Err(e) = ensure_git_repo_dir(app, &a.cwd, a.session_cwd.as_deref()).await {
                return reply::<()>(Err(e));
            }
            reply(crate::forge::forge_choose_repo(a.cwd, a.remote).await)
        }
        "rename_session" => {
            let a = args!(RenameSessionArgs);
            reply(
                crate::session_command::rename_session(
                    app.clone(),
                    state,
                    a.cwd,
                    a.session_id,
                    a.title,
                    a.provider,
                )
                .await,
            )
        }
        "move_session_rank" => {
            let a = args!(MoveSessionRankArgs);
            reply(
                crate::session_command::move_session_rank(
                    app.clone(),
                    state,
                    a.session_id,
                    a.above_id,
                    a.below_id,
                )
                .await,
            )
        }
        "set_workspace_order" => {
            let a = args!(SetWorkspaceOrderArgs);
            reply(crate::settings::set_workspace_order(app.clone(), a.order).await)
        }
        "set_keep_awake" => {
            let a = args!(SetKeepAwakeArgs);
            reply(crate::settings::set_keep_awake(app.clone(), a.enabled).await)
        }
        "set_push_paused" => {
            let a = args!(SetPushPausedArgs);
            reply(crate::settings::set_push_paused(app.clone(), a.paused).await)
        }
        "worktree_status" => {
            let a = args!(WorktreeStatusArgs);
            reply(crate::worktree::worktree_status(state, a.session_id).await)
        }
        "remove_session_worktree" => {
            let a = args!(RemoveSessionWorktreeArgs);
            reply(
                crate::worktree::remove_session_worktree(
                    app.clone(),
                    state,
                    a.session_id,
                    a.expected_path,
                    a.confirmed_pids,
                )
                .await,
            )
        }
        "list_cleanable_worktrees" => reply(crate::worktree::list_cleanable_worktrees(state).await),
        "remove_worktree_path" => {
            let a = args!(RemoveWorktreePathArgs);
            reply(
                crate::worktree::remove_worktree_path(app.clone(), state, a.path, a.confirmed_pids)
                    .await,
            )
        }
        "set_archived" => {
            let a = args!(SetArchivedArgs);
            reply(
                crate::session_command::set_archived(app.clone(), state, a.session_id, a.archived)
                    .await,
            )
        }
        "get_chat_history" => {
            let a = args!(GetChatHistoryArgs);
            reply(
                crate::chat::get_chat_history(state, a.session_id, a.offset, a.full, a.before)
                    .await,
            )
        }
        "chat_journal_snapshot" => {
            let a = args!(ChatJournalSnapshotArgs);
            reply(crate::journal::chat_journal_snapshot(app.clone(), a.session_id, a.before).await)
        }
        "chat_journal_since" => {
            let a = args!(ChatJournalSinceArgs);
            reply(crate::journal::chat_journal_since(a.session_id, a.cursor).await)
        }
        "get_subagent_transcript" => {
            let a = args!(GetSubagentTranscriptArgs);
            reply(crate::chat::get_subagent_transcript(state, a.session_id, a.tool_use_id).await)
        }
        "probe_subagent_states" => {
            let a = args!(ProbeSubagentStatesArgs);
            reply(crate::chat::probe_subagent_states(state, a.session_id, a.tool_use_ids).await)
        }
        "refresh_session_model" => {
            let a = args!(SessionArg);
            reply(crate::chat::refresh_session_model(state, a.session_id).await)
        }
        "refresh_session_todos" => {
            let a = args!(SessionArg);
            reply(crate::chat::refresh_session_todos(state, a.session_id).await)
        }
        "managed_terminal_grid" => {
            let a = args!(SessionArg);
            reply(crate::managed_terminal::managed_terminal_grid(state, a.session_id).await)
        }
        "managed_terminal_frame" => {
            let a = args!(SessionArg);
            reply(crate::managed_terminal::managed_terminal_frame(state, a.session_id).await)
        }
        "managed_terminal_painted" => {
            let a = args!(SessionArg);
            reply(crate::managed_terminal::managed_terminal_painted(state, a.session_id).await)
        }
        "managed_terminal_screen" => {
            let a = args!(SessionArg);
            reply(crate::managed_terminal::managed_terminal_screen(state, a.session_id).await)
        }
        "managed_terminal_snapshot" => {
            let a = args!(ManagedTerminalSnapshotArgs);
            reply(
                crate::managed_terminal::managed_terminal_snapshot(state, a.session_id, a.since)
                    .await,
            )
        }
        "managed_terminal_binding" => {
            let a = args!(SessionArg);
            reply_ok(crate::managed_terminal::managed_terminal_binding(
                state,
                a.session_id,
            ))
        }
        "managed_terminal_pending_launch" => {
            let a = args!(SessionArg);
            reply_ok(crate::managed_terminal::managed_terminal_pending_launch(
                state,
                a.session_id,
            ))
        }
        "write_managed_terminal" => {
            let a = args!(WriteManagedTerminalArgs);
            reply(
                crate::managed_terminal::write_managed_terminal(state, a.session_id, a.data).await,
            )
        }
        "resize_managed_terminal" => {
            let a = args!(ResizeManagedTerminalArgs);
            reply(
                crate::managed_terminal::resize_managed_terminal(
                    state,
                    a.session_id,
                    a.cols,
                    a.rows,
                )
                .await,
            )
        }
        "fit_remote_terminal" => {
            let a = args!(ResizeManagedTerminalArgs);
            reply(
                crate::managed_terminal::fit_remote_terminal(
                    state,
                    a.session_id,
                    a.cols,
                    a.rows,
                )
                .await,
            )
        }
        "start_managed_terminal" => {
            let a = args!(StartManagedTerminalArgs);
            reply(
                crate::managed_terminal::start_managed_terminal(
                    app.clone(),
                    state,
                    a.session_id,
                    a.cols,
                    a.rows,
                    a.options,
                )
                .await,
            )
        }
        "takeover_managed_terminal" => {
            let a = args!(TakeoverManagedTerminalArgs);
            reply(
                crate::terminal::takeover_managed_terminal(
                    app.clone(),
                    state,
                    a.session_id,
                    a.cols,
                    a.rows,
                    a.options,
                )
                .await,
            )
        }
        "stop_managed_terminal" => {
            let a = args!(StopManagedTerminalArgs);
            reply(crate::managed_terminal::stop_managed_terminal(state, a.session_id).await)
        }
        "attach_background_session" => {
            let a = args!(SessionArg);
            reply(crate::managed_terminal::attach_background_session(state, a.session_id).await)
        }
        "send_acp_prompt" => {
            let a = args!(SendAcpPromptArgs);
            reply(crate::acp::send_acp_prompt(app.clone(), a.session_id, a.text, a.attachments).await)
        }
        "cancel_acp_turn" => {
            let a = args!(SessionArg);
            reply(crate::acp::cancel_acp_turn(a.session_id).await)
        }
        "stop_chat_task" => {
            let a = args!(StopChatTaskArgs);
            reply(crate::acp::stop_chat_task(a.session_id, a.item_id).await)
        }
        "undo_chat_turn" => {
            let a = args!(UndoChatTurnArgs);
            reply(crate::acp::undo_chat_turn(app.clone(), a.session_id, a.turn_id).await)
        }
        "continue_chat_turn" => {
            let a = args!(SessionArg);
            reply(crate::acp::continue_chat_turn(app.clone(), a.session_id).await)
        }
        "takeover_chat_session" => {
            let a = args!(SessionArg);
            reply(crate::acp::takeover_chat_session(a.session_id).await)
        }
        "stop_acp_session" => {
            let a = args!(StopAcpSessionArgs);
            reply(crate::acp::stop_acp_session(a.session_id, a.for_terminal).await)
        }
        "delegation_tasks" => {
            let a = args!(SessionArg);
            reply(crate::delegation::delegation_tasks(app.clone(), a.session_id).await)
        }
        "delegation_history" => {
            let a = args!(SessionArg);
            reply(crate::delegation::delegation_history(a.session_id).await)
        }
        "delegation_session_links" => reply(crate::delegation::delegation_session_links().await),
        "delegation_act" => {
            let a = args!(DelegationActArgs);
            reply(crate::delegation::delegation_act(app.clone(), a.session_id, a.action).await)
        }
        "reopen_chat_session" => {
            let a = args!(SessionArg);
            reply(crate::terminal::reopen_chat_session(app.clone(), state, a.session_id).await)
        }
        "continue_in_origin" => {
            let a = args!(SessionArg);
            reply(crate::origin_continue::continue_in_origin(app.clone(), state, a.session_id).await)
        }
        "continue_in_chat" => {
            let a = args!(SessionArg);
            reply(crate::terminal::continue_in_chat(app.clone(), state, a.session_id).await)
        }
        "continue_in_terminal" => {
            let a = args!(ContinueInTerminalArgs);
            reply(crate::terminal::continue_in_terminal(app.clone(), state, a.session_id, a.cols, a.rows).await)
        }
        "clear_chat_context" => {
            let a = args!(SessionArg);
            reply(crate::terminal::clear_chat_context(app.clone(), state, a.session_id).await)
        }
        "fork_chat_session" => {
            let a = args!(SessionArg);
            reply(crate::terminal::fork_chat_session(app.clone(), state, a.session_id).await)
        }
        "send_background_prompt" => {
            let a = args!(SendBackgroundPromptArgs);
            reply(
                crate::managed_terminal::send_background_prompt(state, a.session_id, a.text).await,
            )
        }
        "session_launch_selections" => {
            let a = args!(SessionArg);
            reply(crate::session_command::session_launch_selections(a.session_id).await)
        }
        "set_session_launch_selection" => {
            let a = args!(SetSessionLaunchSelectionArgs);
            reply(
                crate::session_command::set_session_launch_selection(
                    a.session_id,
                    a.option,
                    a.choice,
                )
                .await,
            )
        }
        "pending_interaction" => {
            let a = args!(SessionArg);
            reply_ok(crate::managed_terminal::pending_interaction(
                state,
                a.session_id,
            ))
        }
        // 无参命令,载荷忽略(同 get_settings/host_os)。
        "awaiting_interaction_sessions" => reply_ok(
            crate::managed_terminal::awaiting_interaction_sessions(state),
        ),
        "register_approval_consumer" => {
            let a = args!(RegisterApprovalConsumerArgs);
            reply(crate::managed_terminal::register_approval_consumer(
                state,
                a.session_id,
                remote_consumer_id(&a.consumer_id),
            ))
        }
        "unregister_approval_consumer" => {
            let a = args!(UnregisterApprovalConsumerArgs);
            crate::managed_terminal::unregister_approval_consumer(
                state,
                remote_consumer_id(&a.consumer_id),
            );
            reply_ok(())
        }
        "resolve_pending_approval" => {
            let a = args!(ResolvePendingApprovalArgs);
            reply(
                crate::managed_terminal::resolve_pending_approval(
                    state,
                    a.session_id,
                    a.request_id,
                    a.choice,
                )
                .await,
            )
        }
        "respond_runtime_request" => {
            let a = args!(RespondRuntimeRequestArgs);
            reply(
                crate::managed_terminal::respond_runtime_request(
                    state,
                    a.session_id,
                    a.request_id,
                    a.choice,
                )
                .await,
            )
        }
        "dismiss_interactive_question" => {
            let a = args!(SessionArg);
            crate::managed_terminal::dismiss_interactive_question(state, a.session_id);
            reply_ok(())
        }
        "save_pasted_attachment" => {
            let a = args!(SavePastedAttachmentArgs);
            reply(crate::chat::save_pasted_attachment(a.file_name, a.data_base64).await)
        }
        "resolve_chat_image" => {
            let a = args!(ResolveChatImageArgs);
            reply(
                crate::chat_images::resolve_chat_image_bridged(state.db_path.clone(), a.src, a.session_id)
                    .await,
            )
        }
        "prompt_queue_list" => {
            let a = args!(SessionArg);
            reply(crate::prompt_queue::prompt_queue_list(state, a.session_id))
        }
        "prompt_queue_orphans" => {
            reply(crate::prompt_queue::prompt_queue_orphans(state))
        }
        "prompt_queue_restore_orphan" => {
            let a = args!(PromptQueueEntryArgs);
            reply(crate::prompt_queue::prompt_queue_restore_orphan(state, a.session_id, a.id))
        }
        "checkpoint_turns" => {
            let a = args!(SessionArg);
            reply(crate::checkpoints::checkpoint_turns(state, a.session_id))
        }
        "checkpoint_turn_detail" => {
            let a = args!(CheckpointTurnArgs);
            reply(crate::checkpoints::checkpoint_turn_detail(state, a.session_id, a.turn).await)
        }
        "checkpoint_file_diff" => {
            let a = args!(CheckpointFileArgs);
            reply(crate::checkpoints::checkpoint_file_diff(state, a.session_id, a.turn, a.repo_root, a.path).await)
        }
        "checkpoint_restore" => {
            let a = args!(CheckpointRestoreArgs);
            reply(crate::checkpoints::checkpoint_restore(state, a.session_id, a.turn, a.phase).await)
        }
        "checkpoint_undo" => {
            let a = args!(CheckpointUndoArgs);
            reply(crate::checkpoints::checkpoint_undo(state, a.session_id, a.id).await)
        }
        "prompt_queue_enqueue" => {
            let a = args!(PromptQueueEnqueueArgs);
            reply(crate::prompt_queue::prompt_queue_enqueue(app.clone(), state, a.session_id, a.draft))
        }
        "prompt_queue_edit" => {
            let a = args!(PromptQueueEditArgs);
            reply(crate::prompt_queue::prompt_queue_edit(app.clone(), state, a.session_id, a.id, a.draft))
        }
        "prompt_queue_cancel" => {
            let a = args!(PromptQueueEntryArgs);
            reply(crate::prompt_queue::prompt_queue_cancel(app.clone(), state, a.session_id, a.id))
        }
        "prompt_queue_dispatch_chat" => {
            let a = args!(PromptQueueDispatchChatArgs);
            reply(crate::prompt_queue::prompt_queue_dispatch_chat(app.clone(), state, a.session_id, a.id, a.after_interrupt).await)
        }
        "prompt_queue_claim_batch" => {
            let a = args!(SessionArg);
            reply(crate::prompt_queue::prompt_queue_claim_batch(app.clone(), state, a.session_id))
        }
        "prompt_queue_claim" => {
            let a = args!(PromptQueueEntryArgs);
            reply(crate::prompt_queue::prompt_queue_claim(app.clone(), state, a.session_id, a.id))
        }
        "prompt_queue_finish" => {
            let a = args!(PromptQueueFinishArgs);
            reply(crate::prompt_queue::prompt_queue_finish(app.clone(), state, a.session_id, a.id, a.delivered, a.claimed_at))
        }
        "prompt_queue_reorder" => {
            let a = args!(PromptQueueReorderArgs);
            reply(crate::prompt_queue::prompt_queue_reorder(app.clone(), state, a.session_id, a.ids).await)
        }
        "prompt_queue_retry" => {
            let a = args!(PromptQueueEntryArgs);
            reply(crate::prompt_queue::prompt_queue_retry(app.clone(), state, a.session_id, a.id))
        }
        "prompt_queue_release" => {
            let a = args!(SessionArg);
            reply(crate::prompt_queue::prompt_queue_release(app.clone(), state, a.session_id))
        }
        "list_agents" => reply_ok(crate::list_agents().await),
        "installed_agent_versions" => reply_ok(crate::agent_updates::installed_agent_versions().await),
        "agent_chat_ui" => {
            let a = args!(AgentChatUiArgs);
            reply_ok(crate::agent_chat_ui(a.provider, a.cwd, a.session_id).await)
        }
        "agent_models" => {
            let a = args!(AgentModelsArgs);
            reply_ok(crate::agent_models(a.provider, a.session_id).await)
        }
        "agent_model_catalog" => {
            let a = args!(AgentModelCatalogArgs);
            reply_ok(crate::agent_model_catalog(app.clone(), a.provider, a.session_id, a.cwd).await)
        }
        "model_sources" => {
            let a = args!(AgentModelCatalogArgs);
            reply(crate::model_sources::model_sources(a.provider, a.session_id, a.cwd).await)
        }
        "switch_session_source" => {
            let a = args!(SwitchSessionSourceArgs);
            reply(crate::terminal::source::switch_session_source(
                app.clone(), a.session_id, a.provider, a.from, a.source, a.model,
            ).await)
        }
        "switch_session_engine" => {
            let a = args!(SwitchSessionEngineArgs);
            reply(crate::terminal::engine::switch_session_engine(
                app.clone(), a.session_id, a.from, a.provider, a.source, a.model, a.permission,
            ).await)
        }
        "record_session_settings" => {
            let a = args!(RecordSessionSettingsArgs);
            reply(crate::session_settings::record_session_settings(app.clone(), state, a.session_id, a.model, a.modes).await)
        }
        "queue_session_settings" => {
            let a = args!(QueueSessionSettingsArgs);
            reply_ok(crate::session_settings::queue_session_settings(app.clone(), a.session_id, a.request))
        }
        "queued_session_settings" => {
            let a = args!(SessionArg);
            reply_ok(crate::session_settings::queued_session_settings(a.session_id))
        }
        "take_queued_session_settings" => {
            let a = args!(SessionArg);
            reply_ok(crate::session_settings::take_queued_session_settings(a.session_id))
        }
        "cancel_queued_session_settings" => {
            let a = args!(SessionArg);
            reply_ok(crate::session_settings::cancel_queued_session_settings(a.session_id))
        }
        "session_live_settings" => {
            let a = args!(SessionArg);
            reply(crate::session_settings::session_live_settings(app.clone(), state, a.session_id).await)
        }
        "agent_launch_defaults" => {
            let a = args!(AgentLaunchDefaultsArgs);
            reply_ok(crate::session_settings::agent_launch_defaults(a.provider, a.cwd).await)
        }
        "agent_dynamic_mode_choices" => {
            let a = args!(AgentDynamicModeChoicesArgs);
            reply_ok(crate::session_settings::agent_dynamic_mode_choices(a.provider, a.cwd).await)
        }
        "apply_session_settings" => {
            let a = args!(ApplySessionSettingsArgs);
            reply(
                crate::session_settings::apply_session_settings(
                    app.clone(),
                    state,
                    a.session_id,
                    a.model,
                    a.effort,
                    a.modes,
                    a.current,
                    a.tui,
                )
                .await,
            )
        }
        "new_session" => {
            let a = args!(NewSessionArgs);
            if let Err(e) = crate::delegation::coordinator::reject_options(a.options.as_ref()) {
                return reply::<i64>(Err(e));
            }
            // 只启动托管 PTY，不 reveal（桌面命令的 reveal_session 会在宿主机弹窗/开
            // 外部终端——手机新建会话时桌面凭空开窗不可接受）。
            // 返回值与桌面契约刻意**不同**：桌面命令回 ()（reveal 即导航，前端无需句柄）；
            // 桥没有 reveal 这条导航，把临时负 id 透传给移动页——前端据此立即选中新会话
            // （T-13 binding 轮询认领成真 id），否则用户被丢回「去侧栏选会话」空态。
            // api.ts newSession 为 Promise<number | null>：桌面 undefined→null，桥→temp_id。
            let broker = state.ptys.clone();
            reply(
                crate::terminal::new_session_inner(
                    app.clone(),
                    broker,
                    a.cwd,
                    a.provider,
                    a.options,
                    a.source,
                )
                .await,
            )
        }
        "check_provider_hooks" => {
            let a = args!(CheckProviderHooksArgs);
            reply(crate::install::check_provider_hooks(a.provider).await)
        }
        "repair_provider_hooks" => {
            let a = args!(RepairProviderHooksArgs);
            reply(crate::install::repair_provider_hooks(a.provider).await)
        }
        "list_subdirectories" => {
            let a = args!(ListSubdirectoriesArgs);
            reply(list_subdirectories(a.path).await)
        }
        "forge_accounts" => reply(crate::forge_accounts::forge_accounts_remote().await),
        "get_settings" => reply(
            crate::settings::get_settings()
                .await
                .map(strip_remote_token),
        ),
        "host_os" => reply_ok(crate::host_os()),
        "remote_update_status" => reply_ok(crate::remote_update::remote_update_status(app)),
        "remote_update_check" => reply(crate::remote_update::remote_update_check(app).await),
        "remote_update_start" => reply(crate::remote_update::remote_update_start(app)),
        "file_access_token" => {
            let runtime = app.state::<RemoteRuntime>();
            let inner = runtime.inner.lock().unwrap_or_else(|e| e.into_inner());
            match &inner.running {
                Some(r) => reply_ok(r.file_token.clone()),
                // 请求既然进得来,server 必在跑;此臂只是锁竞态下的兜底。
                None => err_status(StatusCode::SERVICE_UNAVAILABLE, "remote/not_ready"),
            }
        }
        // reply_ok 前提:get_accounts 返回 Vec 而非 Result(Result 会被 serde 包成
        // {"Ok":…} 且照样 200)——改它签名时这里必须复检。
        "get_accounts" => reply_ok(crate::get_accounts().await),
        "refresh_usage" => {
            let a = args!(RefreshUsageArgs);
            reply(crate::refresh_usage(a.provider).await)
        }
        // reply_ok 前提同 get_accounts：list_profiles 返回 Vec 而非 Result。
        "list_profiles" => {
            let a = args!(ProviderArg);
            reply_ok(crate::profile::list_profiles(a.provider).await)
        }
        "refresh_profile_usage" => {
            let a = args!(RefreshProfileUsageArgs);
            reply(crate::refresh_profile_usage(a.provider, a.profile).await)
        }
        "saved_profile_usage" => {
            let a = args!(RefreshProfileUsageArgs);
            reply(crate::saved_profile_usage(a.provider, a.profile).await)
        }
        "profile_token_usage" => {
            let a = args!(ProfileTokenUsageArgs);
            reply(crate::profile_token_usage(app.state(), a.provider, a.profile).await)
        }
        "set_active_profile" => {
            let a = args!(SetActiveProfileArgs);
            reply(crate::profile::set_active_profile(app.clone(), a.provider, a.id).await)
        }
        "sessions_off_active_profile_count" => {
            let a = args!(ProviderArg);
            reply(crate::terminal::sessions_off_active_profile_count(state, a.provider).await)
        }
        "apply_active_profile_to_sessions" => {
            let a = args!(ProviderArg);
            reply(crate::terminal::apply_active_profile_to_sessions(app.clone(), state, a.provider).await)
        }
        // BRIDGED_COMMANDS 有而这里漏写的项落到此处：fail-closed，宁 404 不放行。
        _ => err_status(StatusCode::NOT_FOUND, "remote/unknown_command"),
    }
}

/// Workspace 文件命令的 Remote 适配器。泛型只让真实 HTTP 测试使用 MockRuntime；
/// 生产仍由上面的 Wry dispatch 调用，四条命令共享同一个授权与读盘路径。
async fn dispatch_workspace_file<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    command: &str,
    body: &[u8],
) -> Option<Response> {
    macro_rules! args {
        ($t:ty) => {
            match parse::<$t>(body) {
                Ok(v) => v,
                Err(message) => return Some(err_status(StatusCode::BAD_REQUEST, &message)),
            }
        };
    }
    let response = match command {
        "list_dir_entries" => {
            let a = args!(FilePathArgs);
            let cwd = match ensure_file_root(app, &a.cwd, a.session_cwd.as_deref()).await {
                Ok(cwd) => cwd,
                Err(e) => return Some(reply::<()>(Err(e))),
            };
            reply(crate::fsutil::list_dir_entries(cwd, a.rel).await)
        }
        "read_file_text" => {
            let a = args!(FilePathArgs);
            let cwd = match ensure_file_root(app, &a.cwd, a.session_cwd.as_deref()).await {
                Ok(cwd) => cwd,
                Err(e) => return Some(reply::<()>(Err(e))),
            };
            reply(crate::fsutil::read_file_text(cwd, a.rel).await)
        }
        "read_image_preview" => {
            let a = args!(FilePathArgs);
            let cwd = match ensure_file_root(app, &a.cwd, a.session_cwd.as_deref()).await {
                Ok(cwd) => cwd,
                Err(e) => return Some(reply::<()>(Err(e))),
            };
            reply(crate::fsutil::read_image_preview(cwd, a.rel).await)
        }
        "search_project_files" => {
            let a = args!(FileSearchArgs);
            let cwd = match ensure_file_root(app, &a.cwd, a.session_cwd.as_deref()).await {
                Ok(cwd) => cwd,
                Err(e) => return Some(reply::<()>(Err(e))),
            };
            reply(crate::fsutil::search_project_files(cwd, a.query).await)
        }
        _ => return None,
    };
    Some(response)
}

/// 远端 consumer 强制 `remote:` 前缀（幂等）。在服务端加而非信任前端：桌面端无法
/// 伪造远端身份、远端也无法冒充桌面 consumer（PR2 的租约语义按前缀区分）。
fn remote_consumer_id(raw: &str) -> String {
    if let Some(rest) = raw.strip_prefix("remote:") {
        format!("remote:{rest}")
    } else {
        format!("remote:{raw}")
    }
}

#[derive(serde::Deserialize)]
struct FileQuery {
    path: String,
    #[serde(default)]
    token: String,
}

/// `/file?path=&token=`：替代 convertFileSrc 的图片/附件读取。scope 镜像
/// tauri.conf.json 的 assetProtocol scope（默认账号与各 profile 的 image-cache，
/// 以及 `$TEMP/meowo-paste/**`）——桌面端 convertFileSrc 本来也只放行这几处。
/// 静态 scope 只认 `~/.meowo` 数据根，这里按 `MEOWO_DB` 解析，口径略宽，不会更窄。
async fn file_handler(State(ctx): State<Ctx>, Query(q): Query<FileQuery>) -> Response {
    // 主 token 或 /file 降级凭据(见 Ctx::file_token)均可:降级凭据是 <img src> 的
    // 常规载体,主 token 只在前端尚未领到降级凭据的首屏回退时出现。
    if !token_matches(&ctx.token, &q.token) && !token_matches(&ctx.file_token, &q.token) {
        return err_status(StatusCode::UNAUTHORIZED, "remote/unauthorized");
    }
    let bytes = tauri::async_runtime::spawn_blocking(move || read_scoped_file(&q.path)).await;
    match bytes {
        Ok(Ok(bytes)) => {
            let mime = mime_for(sniff_image_ext(&bytes));
            // 安全头(缺一不可):
            // - no-store:URL query 带 token,不许进浏览器/中间缓存。
            // - nosniff:附件内容用户可控,禁浏览器把 png 猜成 html 一类。
            // - CSP default-src 'none' + sandbox:SVG 附件可含 <script>,经 <img> 加载
            //   不执行,但用户长按「在新标签打开图片」会让它成为同源顶层文档、脚本运行、
            //   读走 localStorage 里的主 token(=write_managed_terminal=宿主命令执行)。
            //   sandbox(无 token)彻底关掉脚本与同源,file_token 分级才不被绕过。
            (
                [
                    ("content-type", mime),
                    ("cache-control", "no-store"),
                    ("x-content-type-options", "nosniff"),
                    ("content-security-policy", "default-src 'none'; sandbox"),
                ],
                bytes,
            )
                .into_response()
        }
        Ok(Err(status)) => err_status(status, "无法读取"),
        Err(_) => err_status(StatusCode::INTERNAL_SERVER_ERROR, "内部错误"),
    }
}

#[derive(serde::Deserialize)]
struct ViewQuery {
    #[serde(default)]
    token: String,
    #[serde(default)]
    k: String,
    #[serde(default)]
    theme: String,
}

/// 手机看 HTML 视图卡（chat_views.rs）。两步：
/// 1. 前端 iframe 带 /file 降级凭据来（`?token=`），校验后 302 到只对这一页有效的口令（`?k=`）；
/// 2. 带 `k` 的请求出页面本体。
///
/// 为什么绕一下：页面是 agent 写的任意脚本，读得到自己的地址。地址里若是降级凭据，页面能把它塞进一个
/// https 图片地址带出去，拿到的人就能读 /file 和 /download；换成每页口令后，带出去的只够再看这一页。
/// 页面响应头带 `sandbox allow-scripts`：与手机页同源也只是不透明源，读不到 localStorage 里的主 token。
/// /view 只要两个凭据和视图目录，不碰 AppHandle：拆成独立小路由，测试能真起服务打（审查第 1 轮要求测真实路由）。
#[derive(Clone)]
struct ViewState {
    token: Arc<str>,
    file_token: Arc<str>,
    root: PathBuf,
}

fn view_router<S: Clone + Send + Sync + 'static>(state: ViewState) -> Router<S> {
    Router::new().route("/view/{name}", get(view_handler)).with_state(state)
}

async fn view_handler(State(ctx): State<ViewState>, Path(name): Path<String>, Query(q): Query<ViewQuery>) -> Response {
    let id = match view_decision(&ctx.token, &ctx.file_token, &name, &q) {
        ViewDecision::NotFound => return err_status(StatusCode::NOT_FOUND, "view/missing"),
        ViewDecision::Unauthorized => return err_status(StatusCode::UNAUTHORIZED, "remote/unauthorized"),
        ViewDecision::Redirect(location) => {
            return (
                StatusCode::FOUND,
                [("location", location), ("cache-control", "no-store".to_string()), ("referrer-policy", "no-referrer".to_string())],
            )
                .into_response();
        }
        ViewDecision::Serve(id) => id,
    };
    let root = ctx.root.clone();
    let served = tauri::async_runtime::spawn_blocking(move || {
        crate::chat_views::serve(&root, Some(&id), "'self'")
    })
    .await;
    let Ok(served) = served else {
        return err_status(StatusCode::INTERNAL_SERVER_ERROR, "内部错误");
    };
    let mut response = (StatusCode::from_u16(served.status).unwrap_or(StatusCode::OK), served.body).into_response();
    for (name, value) in served.headers {
        if let Ok(value) = HeaderValue::from_str(&value) {
            response.headers_mut().insert(name, value);
        }
    }
    response
}

#[derive(Debug, PartialEq)]
enum ViewDecision {
    NotFound,
    Unauthorized,
    Redirect(String),
    Serve(String),
}

/// /view 的鉴权与跳转判定（纯函数，便于测）：指纹不合规 404；没有每页口令时要主 token 或降级凭据，
/// 通过后跳到带每页口令的地址；有口令时只认这一页的口令。
fn view_decision(token: &str, file_token: &str, name: &str, q: &ViewQuery) -> ViewDecision {
    let Some(id) = crate::chat_views::id_from_path(name) else {
        return ViewDecision::NotFound;
    };
    let theme = if q.theme == "dark" { "dark" } else { "light" };
    if q.k.is_empty() {
        if !token_matches(token, &q.token) && !token_matches(file_token, &q.token) {
            return ViewDecision::Unauthorized;
        }
        let key = crate::chat_views::page_key(file_token, id);
        return ViewDecision::Redirect(format!("/view/{id}.html?k={key}&theme={theme}"));
    }
    if !token_matches(&crate::chat_views::page_key(file_token, id), &q.k) {
        return ViewDecision::Unauthorized;
    }
    ViewDecision::Serve(id.to_string())
}

/// 手机下载 AI 交来的文件（send_file，chat_files.rs）。与 /file 的区别：只认交付目录；按块流式发，
/// 几百 MB 的安装包不整个读进内存；带 attachment，浏览器直接存，不在页面里打开。
async fn download_handler(State(ctx): State<Ctx>, Query(q): Query<FileQuery>) -> Response {
    if !token_matches(&ctx.token, &q.token) && !token_matches(&ctx.file_token, &q.token) {
        return err_status(StatusCode::UNAUTHORIZED, "remote/unauthorized");
    }
    let path = q.path.clone();
    let found = tauri::async_runtime::spawn_blocking(move || {
        let file = crate::chat_files::delivered_file(&path)?;
        let len = std::fs::metadata(&file).ok()?.len();
        Some((file, len))
    })
    .await
    .ok()
    .flatten();
    let Some((file, len)) = found else {
        return err_status(StatusCode::NOT_FOUND, "delivered/missing");
    };
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "download".into());
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Vec<u8>, std::io::Error>>(4);
    std::thread::spawn(move || {
        use std::io::Read;
        let mut input = match std::fs::File::open(&file) {
            Ok(input) => input,
            Err(error) => {
                let _ = tx.blocking_send(Err(error));
                return;
            }
        };
        loop {
            let mut chunk = vec![0u8; 256 * 1024];
            match input.read(&mut chunk) {
                Ok(0) => break,
                Ok(read) => {
                    chunk.truncate(read);
                    // 手机断开时接收端没了，send 失败就停。
                    if tx.blocking_send(Ok(chunk)).is_err() {
                        break;
                    }
                }
                Err(error) => {
                    let _ = tx.blocking_send(Err(error));
                    break;
                }
            }
        }
    });
    let body = axum::body::Body::from_stream(ChunkStream(rx));
    let headers = [
        ("content-type", "application/octet-stream".to_string()),
        ("content-length", len.to_string()),
        ("content-disposition", content_disposition(&name)),
        ("cache-control", "no-store".to_string()),
        ("x-content-type-options", "nosniff".to_string()),
        ("content-security-policy", "default-src 'none'; sandbox".to_string()),
    ];
    let mut response = body.into_response();
    for (key, value) in headers {
        if let Ok(value) = HeaderValue::from_str(&value) {
            response.headers_mut().insert(key, value);
        }
    }
    response
}

/// 文件名给浏览器：ASCII 兜底名（非 ASCII 换成 _）+ RFC 5987 的 UTF-8 原名（中文名在手机上照常显示）。
fn content_disposition(name: &str) -> String {
    let ascii: String = name
        .chars()
        .map(|c| if (c.is_ascii_graphic() && c != '"' && c != '\\') || c == ' ' { c } else { '_' })
        .collect();
    let encoded: String = name
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    format!("attachment; filename=\"{ascii}\"; filename*=UTF-8''{encoded}")
}

/// mpsc 接收端当成 Body 要的流（不为这一处引 tokio-stream）。
struct ChunkStream(tokio::sync::mpsc::Receiver<Result<Vec<u8>, std::io::Error>>);

impl futures_core::Stream for ChunkStream {
    type Item = Result<Vec<u8>, std::io::Error>;
    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        self.0.poll_recv(cx)
    }
}

/// 图片按内容嗅探而非扩展名：附件落盘名来自用户文件名，改错扩展名不该导致渲染失败。
/// 只认前端会渲染的几种位图/矢量，其余按二进制流。先走图片目录同一套嗅探（认带 BOM、
/// XML 声明、注释开头的 SVG），认不出再按老规则（首字节 `<` 当 SVG，兼容旧附件）。
fn sniff_image_ext(bytes: &[u8]) -> &'static str {
    if let Some(ext) = meowo_agent::images::sniff_image(bytes) {
        return ext;
    }
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => "png",
        [0xFF, 0xD8, ..] => "jpg",
        [b'G', b'I', b'F', b'8', ..] => "gif",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "webp",
        [b'<', ..] => "svg",
        _ => "",
    }
}

fn file_scope_roots() -> Vec<PathBuf> {
    // 默认账号 + 各 profile 的 image-cache（profile 设了 CLAUDE_CONFIG_DIR，图片不在
    // ~/.claude 下）。每次请求现扫：新加的账号不必重启远程服务即可读图。
    let mut roots = meowo_agent::plugins::claude::transcript::image_cache_dirs();
    // Meowo 自己的图片目录（~/.meowo/images）与旧数据的 $TEMP/meowo-paste。
    roots.extend(meowo_agent::images::readable_roots());
    roots
}

fn read_scoped_file(raw: &str) -> Result<Vec<u8>, StatusCode> {
    let path = path_within_roots(raw, &file_scope_roots()).ok_or(StatusCode::FORBIDDEN)?;
    std::fs::read(path).map_err(|_| StatusCode::NOT_FOUND)
}

/// 请求路径与各 root **两侧都 canonicalize** 后做前缀比对：规避 `..` 逃逸、符号链接
/// 逃逸与 Windows `\\?\` 前缀不一致。root 不存在（canonicalize 失败）按不放行。
/// 纯函数便于单测。
fn path_within_roots(raw: &str, roots: &[PathBuf]) -> Option<PathBuf> {
    // UNC / 设备路径：canonicalize 本身就会发起 SMB 连接（可能带出 NTLM 凭据），必须在它之前拒。
    if !meowo_agent::images::is_local_absolute(raw) {
        return None;
    }
    let requested = FsPath::new(raw).canonicalize().ok()?;
    if !requested.is_file() {
        return None;
    }
    for root in roots {
        if let Ok(root) = root.canonicalize() {
            if requested.starts_with(&root) {
                return Some(requested);
            }
        }
    }
    None
}

/// 手机 SPA 静态托管（手写 ServeDir-lite，不引 tower-http）。产物目录：
/// release 走 resource_dir()/dist-mobile（PR3 接 bundle.resources），debug 回退
/// 仓库内 dist-mobile 便于本地调试。目录缺失 → 404 提示先构建。
///
/// 压缩与缓存：vite.mobile.config.ts 给 assets/ 下的文本产物预生成同名 .br，客户端
/// Accept-Encoding 含 br 且 .br 在场就回它（首屏 1.1MB → 约 0.45MB）；没有 .br 或客户端
/// 不收就回原文件，行为不变。assets/ 文件名带内容哈希，标一年 immutable，二次打开零下载；
/// mobile.html 不带哈希，no-cache 让浏览器每次回源确认（1KB，代价可忽略）。
async fn static_handler(
    State(ctx): State<Ctx>,
    headers: HeaderMap,
    uri: axum::http::Uri,
) -> Response {
    let Some(root) = static_root(&ctx.app) else {
        return err_status(
            StatusCode::NOT_FOUND,
            "手机端页面未构建（bun run build:mobile）",
        );
    };
    let Some(rel) = sanitize_static_path(uri.path()) else {
        return err_status(StatusCode::NOT_FOUND, "无此资源");
    };
    let wants_br = headers
        .get("accept-encoding")
        .and_then(|v| v.to_str().ok())
        .is_some_and(accepts_brotli);
    let full = root.join(&rel);
    let read = tauri::async_runtime::spawn_blocking(move || {
        if wants_br {
            let mut br = full.clone().into_os_string();
            br.push(".br");
            if let Ok(bytes) = std::fs::read(br) {
                return Ok((bytes, true));
            }
        }
        std::fs::read(full).map(|bytes| (bytes, false))
    })
    .await;
    match read {
        Ok(Ok((bytes, brotli))) => {
            let ext = rel.rsplit('.').next().unwrap_or("");
            let mut resp = (
                [
                    ("content-type", mime_for(ext)),
                    ("cache-control", cache_control_for(&rel)),
                    // 同一 URL 按 Accept-Encoding 回不同实体，中间缓存必须按它分桶。
                    ("vary", "accept-encoding"),
                ],
                bytes,
            )
                .into_response();
            if brotli {
                resp.headers_mut()
                    .insert("content-encoding", HeaderValue::from_static("br"));
            }
            resp
        }
        _ => err_status(StatusCode::NOT_FOUND, "无此资源"),
    }
}

/// Accept-Encoding 里是否接受 brotli：逐项拆 `br;q=0.8`，`q=0` 视为明确拒绝。
/// 不处理 `*`——只有显式列出 br 的客户端才给压缩体，保守但不会送出对方解不开的东西。
fn accepts_brotli(accept_encoding: &str) -> bool {
    accept_encoding.split(',').any(|item| {
        let mut parts = item.split(';');
        let name = parts.next().unwrap_or("").trim();
        if !name.eq_ignore_ascii_case("br") {
            return false;
        }
        !parts.any(|p| {
            p.trim()
                .strip_prefix("q=")
                .and_then(|q| q.trim().parse::<f32>().ok())
                .is_some_and(|q| q == 0.0)
        })
    })
}

/// 缓存策略：assets/ 下文件名带 vite 内容哈希，改内容必换名，可放心长缓存；其余
/// （mobile.html）名字固定，每次回源确认。
fn cache_control_for(rel: &str) -> &'static str {
    if rel.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    }
}

/// debug 下仓库内的 dist-mobile。包目录取运行时环境变量（tauri dev 经 cargo run 启动，
/// cargo 会设它），不用编译期 env!()：多个 worktree 共用 CARGO_TARGET_DIR 时产物会被
/// 复用，env!() 烙进去的是别的 worktree 的路径（2026-11-10
/// 复现脚本实测）。没设或目录不在返回 None，由调用方退回打包资源。
#[cfg_attr(not(debug_assertions), allow(dead_code))]
fn dev_static_root(manifest_dir: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    let dev = PathBuf::from(manifest_dir?).join("../dist-mobile");
    dev.is_dir().then_some(dev)
}

fn static_root(app: &tauri::AppHandle) -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    if let Some(dev) = dev_static_root(std::env::var_os("CARGO_MANIFEST_DIR").as_deref()) {
        return Some(dev);
    }
    // tauri.conf.json 用 map 形式 `resources: { "../dist-mobile": "dist-mobile" }` 打包:
    // 落点钉在 resource_dir()/dist-mobile。列表形式 `["../dist-mobile"]` 在 tauri-cli
    // 2.11.2 实测静默打包不出任何文件(解包安装器验证过),不要改回去。仍保留 `_up_`
    // 探测位:列表形式修好后若有人切回,`..` 会折叠成 `_up_` 段,双探不误伤。
    let base = app.path().resource_dir().ok()?;
    [
        base.join("dist-mobile"),
        base.join("_up_").join("dist-mobile"),
    ]
    .into_iter()
    .find(|d| d.is_dir())
}

/// URL path → 产物目录内相对路径。只接受 `[A-Za-z0-9._@-]` 的单纯段（vite 产物
/// 命名域；`@` 来自 `128x128@2x.png` 这类图标名，曾被拒成 404 致手机页 Logo 裂图），
/// 任何 `..`/盘符/反斜杠/空段直接拒绝。`/` → mobile.html。纯函数便于单测。
fn sanitize_static_path(path: &str) -> Option<String> {
    if path == "/" {
        return Some("mobile.html".into());
    }
    let mut parts = Vec::new();
    for seg in path.trim_start_matches('/').split('/') {
        if seg.is_empty()
            || seg.starts_with('.')
            || !seg
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '@'))
        {
            return None;
        }
        parts.push(seg);
    }
    Some(parts.join("/"))
}

fn mime_for(ext: &str) -> &'static str {
    match ext {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript",
        "css" => "text/css",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {

    /// 真起 /view 路由打一遍：带降级凭据 302 到每页口令、跟着口令拿到页面且响应头带沙箱 CSP；
    /// 不带凭据 401、口令换页 401、越界 404；页面被清理时回失效页。
    #[test]
    fn view_route_serves_pages_over_real_http() {
        use std::io::{Read, Write};
        let root = std::env::temp_dir().join(format!("meowo-view-route-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let id = "ab".repeat(16);
        std::fs::write(root.join(format!("{id}.html")), "<p>hello view</p>").unwrap();
        let router: Router = view_router(ViewState { token: "main-token".into(), file_token: "file-token".into(), root: root.clone() });
        let addr = tauri::async_runtime::block_on(async move {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            tauri::async_runtime::spawn(async move { axum::serve(listener, router).await.unwrap() });
            addr
        });
        let get = |path: &str| -> String {
            let mut s = std::net::TcpStream::connect(addr).unwrap();
            write!(s, "GET {path} HTTP/1.1
Host: 127.0.0.1
Connection: close

").unwrap();
            let mut out = String::new();
            s.read_to_string(&mut out).unwrap();
            out
        };
        let status = |r: &str| r.split_whitespace().nth(1).unwrap_or("").to_string();
        assert_eq!(status(&get(&format!("/view/{id}.html"))), "401");
        assert_eq!(status(&get(&format!("/view/{id}.html?token=nope"))), "401");
        assert_eq!(status(&get("/view/..%2F..%2Fboard.db?token=file-token")), "404");
        let hop = get(&format!("/view/{id}.html?token=file-token&theme=dark"));
        assert_eq!(status(&hop), "302", "{hop}");
        let location = hop.lines().find_map(|l| l.strip_prefix("location: ")).unwrap().trim().to_string();
        assert!(!location.contains("token"), "{location}");
        let page = get(&location);
        assert_eq!(status(&page), "200", "{page}");
        assert!(page.contains("hello view") && page.contains("ui/notifications/size-changed"));
        let lower = page.to_ascii_lowercase();
        assert!(lower.contains("content-security-policy: default-src 'none'") && lower.contains("sandbox allow-scripts"));
        assert!(lower.contains("x-content-type-options: nosniff") && lower.contains("cache-control: no-store"));
        let key = location.split("k=").nth(1).unwrap().split('&').next().unwrap();
        assert_eq!(status(&get(&format!("/view/{}.html?k={key}", "cd".repeat(16)))), "401");
        std::fs::remove_file(root.join(format!("{id}.html"))).unwrap();
        let gone = get(&location);
        assert!(gone.contains("meowo/view-missing"), "{gone}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn view_route_trades_credentials_for_a_per_page_key() {
        let id = "ab".repeat(16);
        let q = |token: &str, k: &str| ViewQuery { token: token.into(), k: k.into(), theme: "dark".into() };
        // 没凭据、凭据不对、指纹越界：不出页面。
        assert_eq!(view_decision("main", "file", &format!("{id}.html"), &q("", "")), ViewDecision::Unauthorized);
        assert_eq!(view_decision("main", "file", &format!("{id}.html"), &q("nope", "")), ViewDecision::Unauthorized);
        assert_eq!(view_decision("main", "file", "..%2F..%2Fboard.db", &q("file", "")), ViewDecision::NotFound);
        assert_eq!(view_decision("main", "file", "../secret.html", &q("file", "")), ViewDecision::NotFound);
        // 降级凭据换成每页口令，跳转地址里不再有凭据。
        let ViewDecision::Redirect(location) = view_decision("main", "file", &format!("{id}.html"), &q("file", "")) else {
            panic!("应当跳转");
        };
        assert!(!location.contains("token="), "{location}");
        let key = crate::chat_views::page_key("file", &id);
        assert_eq!(location, format!("/view/{id}.html?k={key}&theme=dark"));
        assert_eq!(view_decision("main", "file", &format!("{id}.html"), &q("", &key)), ViewDecision::Serve(id.clone()));
        // 这一页的口令换不来别的页面；重启（降级凭据换新）后旧口令作废。
        let other = "cd".repeat(16);
        assert_eq!(view_decision("main", "file", &format!("{other}.html"), &q("", &key)), ViewDecision::Unauthorized);
        assert_eq!(view_decision("main", "file2", &format!("{id}.html"), &q("", &key)), ViewDecision::Unauthorized);
    }
    use super::*;

    /// 声明收 gzip 的大响应压缩且能解回原文；不收 gzip 或太小的原样发。
    #[test]
    fn rpc_response_gzips_only_when_accepted_and_large() {
        use std::io::Read;
        let json = serde_json::to_vec(&serde_json::json!({ "items": vec!["一行改动 diff 文本"; 2000] })).unwrap();
        let headers = |enc: &str| {
            let mut h = HeaderMap::new();
            h.insert(axum::http::header::ACCEPT_ENCODING, HeaderValue::from_str(enc).unwrap());
            h
        };
        let run = |body: Vec<u8>, h: HeaderMap| {
            tauri::async_runtime::block_on(async move {
                let resp = gzip_if_accepted(Response::new(axum::body::Body::from(body)), &h).await;
                let enc = resp.headers().get(axum::http::header::CONTENT_ENCODING).map(|v| v.to_str().unwrap().to_string());
                (enc, axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap().to_vec())
            })
        };
        let (enc, gz) = run(json.clone(), headers("gzip, deflate, br"));
        assert_eq!(enc.as_deref(), Some("gzip"));
        assert!(gz.len() * 5 < json.len(), "压后 {} 字节，原 {} 字节", gz.len(), json.len());
        let mut back = Vec::new();
        flate2::read::GzDecoder::new(&gz[..]).read_to_end(&mut back).unwrap();
        assert_eq!(back, json);
        assert_eq!(run(json.clone(), headers("br")), (None, json));
        assert_eq!(run(b"{}".to_vec(), headers("gzip")), (None, b"{}".to_vec()));
    }

    /// HTTP 适配器测试之外，再钉住它挂在生产 token、白名单与 dispatch 的同一入口上。
    #[test]
    fn workspace_file_adapter_is_wired_into_production_rpc_gate() {
        for command in ["list_dir_entries", "read_file_text", "read_image_preview", "search_project_files"] {
            assert!(BRIDGED_COMMANDS.contains(&command));
        }
        let source = include_str!("remote.rs");
        let handler = source.split("async fn rpc_handler(").nth(1).unwrap();
        assert!(handler.contains("token_matches(&ctx.token, provided)"));
        assert!(handler.contains("BRIDGED_COMMANDS.contains(&command.as_str())"));
        assert!(handler.contains("dispatch(&ctx.app, &command, &body)"));
        let dispatch = source.split("async fn dispatch(app:").nth(1).unwrap();
        let delegated = dispatch.find("dispatch_workspace_file(app, command, body)").unwrap();
        assert!(delegated < dispatch.find("macro_rules! args").unwrap());
    }

    async fn mock_workspace_file_rpc(
        State(app): State<tauri::AppHandle<tauri::test::MockRuntime>>,
        Path(command): Path<String>,
        body: axum::body::Bytes,
    ) -> Response {
        dispatch_workspace_file(&app, &command, &body)
            .await
            .unwrap_or_else(|| err_status(StatusCode::NOT_FOUND, "remote/unknown_command"))
    }

    /// 真走 /rpc：授权挂载目录能列目录、读当前文本；其他根目录和父目录逃逸都不能读到内容。
    #[test]
    fn workspace_files_are_served_over_real_rpc_only_inside_granted_roots() {
        use std::io::{Read, Write};
        let base = std::env::temp_dir().join(format!("meowo-workspace-rpc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let projects = base.with_extension("projects");
        let _ = std::fs::remove_dir_all(&projects);
        let attached = projects.join("attached");
        let outside = projects.join("outside");
        std::fs::create_dir_all(&attached).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(attached.join("note.ts"), "export const edited = true;\n").unwrap();
        std::fs::write(attached.join("icon.svg"), "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1\" height=\"1\"><rect width=\"1\" height=\"1\" fill=\"red\"/></svg>").unwrap();
        std::fs::write(outside.join("secret.txt"), "not for remote").unwrap();

        let db_path = base.join("board.db");
        let workspace_root = base.join("workspaces");
        let attached_s = attached.to_string_lossy().into_owned();
        let ws = crate::workspace::create_in(&workspace_root, "shop", std::slice::from_ref(&attached_s), 1).unwrap();
        let store = crate::open_store(&db_path).unwrap();
        let project = store.upsert_project_by_root(&ws.hub, "shop", 1).unwrap();
        let (session_id, _) = store.start_session(project, "session-workspace-rpc", 1).unwrap();
        store.set_session_cwd(session_id, &ws.hub, 1).unwrap();
        // 即便另一个会话确实以 Meowo 数据目录的上级为 cwd，文件授权仍必须拒绝。
        std::fs::write(base.join("settings.json"), "remote-secret").unwrap();
        let base_s = base.to_string_lossy().into_owned();
        let data_project = store.upsert_project_by_root(&base_s, "data", 2).unwrap();
        let (data_session, _) = store.start_session(data_project, "session-data-root", 2).unwrap();
        store.set_session_cwd(data_session, &base_s, 2).unwrap();
        let data_child = base.join("projects").join("private");
        std::fs::create_dir_all(&data_child).unwrap();
        std::fs::write(data_child.join("task.md"), "private-lead-data").unwrap();
        let data_child_s = data_child.to_string_lossy().into_owned();
        let child_project = store.upsert_project_by_root(&data_child_s, "private", 3).unwrap();
        let (child_session, _) = store.start_session(child_project, "session-data-child", 3).unwrap();
        store.set_session_cwd(child_session, &data_child_s, 3).unwrap();
        // 会话开在主仓库、agent 在旁边的 worktree 里改（2026-12-07 用户：手机「文件」也要切得过去）。
        let git = |dir: &std::path::Path, args: &[&str]| {
            let out = std::process::Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        };
        let main = projects.join("main");
        let worktree = projects.join("main-feat");
        std::fs::create_dir_all(main.join("docs")).unwrap();
        std::fs::write(main.join("docs").join("guide.md"), "main-subdir-doc").unwrap();
        git(&main, &["init", "-q", "-b", "main"]);
        git(&main, &["add", "-A"]);
        git(&main, &["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "commit", "-q", "-m", "init"]);
        git(&main, &["worktree", "add", "-q", "-b", "feat/x", worktree.to_str().unwrap()]);
        std::fs::write(worktree.join("feature.rs"), "worktree-edit").unwrap();
        let main_s = main.to_string_lossy().into_owned();
        let main_project = store.upsert_project_by_root(&main_s, "main", 4).unwrap();
        let (main_session, _) = store.start_session(main_project, "session-main-repo", 4).unwrap();
        store.set_session_cwd(main_session, &main_s, 4).unwrap();
        drop(store);

        let app = tauri::test::mock_app();
        app.manage(crate::AppState {
            db_path: db_path.clone(),
            tx_cache: Default::default(),
            chat_mtimes: Default::default(),
            process_snapshots: Default::default(),
            session_runtimes: Default::default(),
            confirms: Default::default(),
            update: Default::default(),
            downloaded_update: Default::default(),
            update_downloading: Default::default(),
            update_download_cancel: tokio::sync::watch::channel(false).0,
            update_cancel_superseded: Default::default(),
            update_rollback: Default::default(),
            update_slot_rollback: Default::default(),
            update_progress: Default::default(),
            ptys: Default::default(),
            bg_ptys: Default::default(),
        });
        let router = Router::new()
            .route("/rpc/{command}", post(mock_workspace_file_rpc))
            .with_state(app.handle().clone());
        let addr = tauri::async_runtime::block_on(async move {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            tauri::async_runtime::spawn(async move { axum::serve(listener, router).await.unwrap() });
            addr
        });
        let post = |command: &str, payload: serde_json::Value| {
            let body = serde_json::to_vec(&payload).unwrap();
            let mut stream = std::net::TcpStream::connect(addr).unwrap();
            write!(
                stream,
                "POST /rpc/{command} HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Meowo-Token: test-token\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            ).unwrap();
            stream.write_all(&body).unwrap();
            let mut out = String::new();
            stream.read_to_string(&mut out).unwrap();
            out
        };
        let args = serde_json::json!({ "cwd": attached_s, "rel": "note.ts", "sessionCwd": ws.hub });
        let listed = post("list_dir_entries", serde_json::json!({ "cwd": attached_s, "rel": "", "sessionCwd": ws.hub }));
        assert!(listed.starts_with("HTTP/1.1 200"), "{listed}");
        assert!(listed.contains("note.ts"), "{listed}");
        let read = post("read_file_text", args.clone());
        assert!(read.starts_with("HTTP/1.1 200"), "{read}");
        assert!(read.contains("edited = true"), "{read}");
        let searched = post("search_project_files", serde_json::json!({ "cwd": attached_s, "query": "edited", "sessionCwd": ws.hub }));
        assert!(searched.starts_with("HTTP/1.1 200") && searched.contains("note.ts"), "{searched}");
        let image = post("read_image_preview", serde_json::json!({ "cwd": attached_s, "rel": "icon.svg", "sessionCwd": ws.hub }));
        assert!(image.starts_with("HTTP/1.1 200") && image.contains("dataUrl"), "{image}");
        let denied = post("read_file_text", serde_json::json!({ "cwd": outside, "rel": "secret.txt", "sessionCwd": ws.hub }));
        assert!(denied.starts_with("HTTP/1.1 400"), "{denied}");
        assert!(denied.contains("remote/not_session_dir"), "{denied}");
        assert!(!denied.contains("not for remote"), "{denied}");
        let data_denied = post("read_file_text", serde_json::json!({ "cwd": base_s, "rel": "settings.json", "sessionCwd": base_s }));
        assert!(data_denied.starts_with("HTTP/1.1 400"), "{data_denied}");
        assert!(data_denied.contains("remote/not_session_dir"), "{data_denied}");
        assert!(!data_denied.contains("remote-secret"), "{data_denied}");
        let child_denied = post("read_file_text", serde_json::json!({ "cwd": data_child_s, "rel": "task.md", "sessionCwd": data_child_s }));
        assert!(child_denied.starts_with("HTTP/1.1 400"), "{child_denied}");
        assert!(child_denied.contains("remote/not_session_dir"), "{child_denied}");
        assert!(!child_denied.contains("private-lead-data"), "{child_denied}");
        let escape = post("read_file_text", serde_json::json!({ "cwd": attached_s, "rel": "../outside/secret.txt", "sessionCwd": ws.hub }));
        assert!(escape.starts_with("HTTP/1.1 400"), "{escape}");
        assert!(!escape.contains("not for remote"), "{escape}");
        // 相关 worktree 与会话子目录：列目录、读文本都走同一道授权放行。
        let worktree_s = worktree.to_string_lossy().into_owned();
        let wt_listed = post("list_dir_entries", serde_json::json!({ "cwd": worktree_s, "rel": "", "sessionCwd": main_s }));
        assert!(wt_listed.starts_with("HTTP/1.1 200") && wt_listed.contains("feature.rs"), "{wt_listed}");
        let wt_read = post("read_file_text", serde_json::json!({ "cwd": worktree_s, "rel": "feature.rs", "sessionCwd": main_s }));
        assert!(wt_read.starts_with("HTTP/1.1 200") && wt_read.contains("worktree-edit"), "{wt_read}");
        let sub_s = main.join("docs").to_string_lossy().into_owned();
        let sub_read = post("read_file_text", serde_json::json!({ "cwd": sub_s, "rel": "guide.md", "sessionCwd": main_s }));
        assert!(sub_read.starts_with("HTTP/1.1 200") && sub_read.contains("main-subdir-doc"), "{sub_read}");
        // 同一个主仓库会话借不到无关目录。
        let unrelated = post("read_file_text", serde_json::json!({ "cwd": outside, "rel": "secret.txt", "sessionCwd": main_s }));
        assert!(unrelated.starts_with("HTTP/1.1 400") && !unrelated.contains("not for remote"), "{unrelated}");
        let _ = std::fs::remove_dir_all(&base);
        let _ = std::fs::remove_dir_all(&projects);
    }

    #[test]
    fn dev_static_root_follows_runtime_manifest_dir() {
        // 运行时给哪个包目录就找它旁边的 dist-mobile；没给或目录不在 → None 交给打包资源兜底
        let base = std::env::temp_dir().join(format!("meowo-dev-root-{}", std::process::id()));
        let manifest = base.join("src-tauri");
        std::fs::create_dir_all(&manifest).unwrap();
        assert_eq!(dev_static_root(Some(manifest.as_os_str())), None);
        std::fs::create_dir_all(base.join("dist-mobile")).unwrap();
        let got = dev_static_root(Some(manifest.as_os_str())).unwrap();
        assert!(got.ends_with("dist-mobile") && got.starts_with(&manifest));
        assert_eq!(dev_static_root(None), None);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn direct_pairing_tracks_access_and_never_reuses_http_credentials() {
        let token = "ab".repeat(32);
        let origin = "https://p2p.meowo.io";
        let key = |enabled, url: &str, secret: &str| {
            direct::config(enabled, url, secret).map(|c| c.key)
        };
        assert_eq!(key(false, origin, &token), None);
        for url in ["", "http://insecure.workers.dev", "https://u@x.y.workers.dev", "https://x.y.workers.dev.evil", "https://x.y.workers.dev/path"] {
            assert_eq!(key(true, url, &token), None);
        }
        assert_eq!(key(true, origin, ""), None);
        let first = key(true, origin, &token).unwrap();
        assert_eq!(key(true, "https://p2p.meowo.io.example.com", &token), None);
        assert!(key(true, "https://meowo.example.workers.dev", &token).is_some());
        assert_eq!(first.len(), 64);
        assert_ne!(first, token);
        assert_ne!(key(true, origin, &"cd".repeat(32)), Some(first.clone()));
        assert_ne!(key(true, "https://new.example.workers.dev", &token), Some(first));
        for name in ["direct_request", "direct_config", "direct_port_open", "direct_port_close", "remote_access_info", "regenerate_remote_token", "direct_relay", "direct_relay_address", "direct_relay_status", "copy_direct_relay", "set_direct_relay", "set_direct_relay_enabled"] {
            assert!(!BRIDGED_COMMANDS.contains(&name));
        }
    }

    #[test]
    fn token_compare_rejects_mismatch_and_empty() {
        assert!(token_matches("abcd", "abcd"));
        assert!(!token_matches("abcd", "abce"));
        assert!(!token_matches("abcd", "abc"));
        assert!(!token_matches("", ""));
        assert!(!token_matches("abcd", ""));
    }

    #[test]
    fn generated_tokens_are_long_and_unique() {
        let a = generate_token().unwrap();
        let b = generate_token().unwrap();
        assert_eq!(a.len(), 64);
        assert_ne!(a, b);
        assert!(a.len() >= MIN_TOKEN_LEN);
    }

    /// 白名单与 dispatch 手工分列两处,易漂移:白名单有、match 漏写 arm 的命令会撞
    /// `_ => 404` 静默变哑(看着已放行、实际永远「未知命令」)。逐条断言每个白名单命令
    /// 在本文件源码里有 `"<cmd>" =>` 臂——dispatch 里没有组合臂(唯一的 `|` 在 mime_for),
    /// substring 命中即等价「有独立臂」。反向(有臂无白名单)不查:那种命令 rpc_handler
    /// 的白名单前置检查直接 404,不构成越权,只是死代码。
    #[test]
    fn every_bridged_command_has_a_dispatch_arm() {
        let src = include_str!("remote.rs");
        for cmd in BRIDGED_COMMANDS {
            let needle = format!("\"{cmd}\" =>");
            assert!(
                src.contains(&needle),
                "{cmd} 在白名单但 dispatch 无对应臂——会静默 404"
            );
        }
    }

    /// 白名单是 default-deny 的唯一事实源：敏感命令绝不许出现。此测试是审计基线的
    /// 可执行形式——往名单里加这些项必须先过这里。
    #[test]
    fn bridged_commands_exclude_sensitive_surface() {
        const FORBIDDEN: &[&str] = &[
            "get_relay_secrets",
            "set_relay_secret",
            // API 账号的密钥：明文回读与写入都只走本机。
            "get_profile_api_secret",
            "create_api_profile",
            "update_api_profile",
            "list_profile_api_models",
            "set_settings",
            "open_url",
            "open_link",
            "open_path_with",
            "open_project_dir",
            // 在宿主上拉起编辑器（对话窗标题栏），与打开目录同属宿主执行类。
            "open_folder_in",
            "list_folder_editors",
            // 往宿主磁盘写文件（对话导出），同属宿主执行类。
            "export_text_file",
            // 诊断日志：一个往宿主磁盘写日志，一个把日志导出到任意路径。手机端不需要。
            "diag_log",
            "export_diag_log",
            // 在宿主上开窗。
            "open_session_admin",
            "reveal_path_in_file_manager",
            // AI 交给用户的文件：在宿主上打开、定位、另存为都是宿主执行类，手机端走 /download。
            "open_delivered_file",
            "reveal_delivered_file",
            "save_delivered_file",
            // 终端路径定位不限 cwd，更不能让手机端触发。
            "reveal_terminal_path",
            // 任意路径探测只给桌面。手机点对话链接时通过已校验会话目录的文件接口读取。
            "terminal_paths_exist",
            "can_preview_file",
            "open_chat_file",
            "open_attached_terminal",
            "open_chat_window",
            "confirm_dialog",
            "login_agent",
            "api_key_login",
            // 账号管理里需要交互式终端或不可逆的部分仍只在电脑上做（2026-11-15 只放行看与切换）。
            "logout_agent",
            // 代码托管账号（含 github.com）：令牌进的是这台电脑的凭据库，添加、退出、登录只在桌面做。
            "forge_account_add",
            "forge_account_remove",
            "forge_login_start",
            "forge_login_cancel",
            // 设置 › 代码托管 › Git 的改身份命令：手机上没有设置窗，用不到它。手机端改提交身份照旧走白名单里的
            // git_set_identity（提交报 git/identity 时的就地对话框），两者写的都是这台电脑的全局 user.name / user.email，
            // 用同一套校验（git_tool::validate），所以不开第二个入口。
            "git_identity_set",
            "create_profile",
            "rename_profile",
            "delete_profile",
            "merge_profile_into_default",
            "install_agent",
            "check_update",
            "download_update",
            "install_downloaded_update",
            // 文件浏览四命令已按 2026-12-07 leader 决定放行，统一走 ensure_file_root。
            // git_diff_summary / git_file_diff 已按用户决定放行（2026-10-31），收口在
            // ensure_session_dir + changed_file_listed，由各自的单测钉住；「更改」面板写操作
            // 2026-11-09 放行（模块头「例外」）；git_pull_request 等其余 git_* 仍拒。
            // 同步推送：手机 RPC 等不了首推的几十秒，手机走 git_push_start + git_job_status。
            "git_push",
            // 折叠目录的「加入 .gitignore」改的是仓库里的配置文件，手机端不给（2026-11-10 leader 定）。
            "git_ignore_dir",
            "set_autostart",
            "clipboard_text",
            "clipboard_set_image",
            // 读回的是这台电脑的屏幕内容，手机端不许触发。
            "capture_screen_region",
            // 本机各 agent 装了哪些技能/MCP/钩子（设置 › 扩展页），手机用不着，不外露。
            "list_agent_extensions",
            // 对话窗面板里的普通 shell：在宿主上开进程、往里敲命令，宿主执行类。
            "shell_terminal_open",
            "shell_terminal_list",
            "shell_terminal_attach",
            "shell_terminal_detach",
            "shell_terminal_write",
            "shell_terminal_resize",
            "shell_terminal_close",
            "shell_terminal_busy",
            "shell_terminal_list_all",
            // 面板浏览器：在宿主上开网页（子 webview），同属宿主执行类。
            "browser_pane_open",
            "browser_pane_list",
            "browser_pane_set_bounds",
            "browser_pane_navigate",
            "browser_pane_action",
            "browser_pane_close",
            "browser_pane_set_agent_paused",
            "browser_pane_answer_permission",
            "browser_pane_reveal_download",
            "browser_ext_list",
            "browser_ext_set_enabled",
            "browser_ext_toggle",
            "browser_ext_add_custom",
            "browser_ext_remove_custom",
            "browser_ext_open_page",
        ];
        for cmd in FORBIDDEN {
            assert!(
                !BRIDGED_COMMANDS.contains(cmd),
                "{cmd} 属拒绝面，绝不许进远程白名单"
            );
        }
        // 抽查核心放行项在场（防手滑清空名单导致整功能静默变哑）。
        for cmd in [
            "get_chat_history",
            "write_managed_terminal",
            "stop_managed_terminal",
            "pending_interaction",
            "respond_runtime_request",
            "awaiting_interaction_sessions",
            "list_subdirectories",
            "get_accounts",
            "refresh_usage",
            "list_profiles",
            "set_active_profile",
            "apply_active_profile_to_sessions",
            "model_sources",
            "switch_session_source",
            "switch_session_engine",
            "delegation_tasks",
            "delegation_act",
        ] {
            assert!(BRIDGED_COMMANDS.contains(&cmd), "{cmd} 应在白名单");
        }
    }

    /// /rpc get_settings 的出口消毒:remote_access_token 绝不回显(安全语义,曾无测试
    /// 裸奔——自审)。其余字段原样。
    #[test]
    fn strip_remote_token_blanks_only_the_token() {
        let s = crate::settings::Settings {
            remote_access_token: "1f1325d4deadbeef".into(),
            remote_direct_relay: "turn://relaysecretfeedface00@203.0.113.5:3478".into(),
            remote_access_port: 18621,
            remote_access_enabled: true,
            ..Default::default()
        };
        let out = strip_remote_token(s);
        assert_eq!(out.remote_access_token, "");
        assert_eq!(out.remote_direct_relay, "");
        assert_eq!(out.remote_access_port, 18621);
        assert!(out.remote_access_enabled);
    }

    /// 前端 RemoteAccessInfo 类型按 camelCase 读 `lastError`：serde rename 一旦失守,
    /// 设置页错误提示与 QR 端口会静默取到 undefined。
    #[test]
    fn remote_access_info_serializes_camel_case() {
        let info = RemoteAccessInfo {
            direct: None,
            enabled: true,
            port: 18620,
            token: "tok".into(),
            ips: vec![IpCandidate {
                ip: "192.168.1.5".into(),
                kind: "lan",
            }],
            last_error: Some("端口占用".into()),
            bound_port: Some(18621),
        };
        let json = serde_json::to_string(&info).unwrap();
        assert!(json.contains(r#""lastError":"端口占用""#), "{json}");
        assert!(
            json.contains(r#""ips":[{"ip":"192.168.1.5","kind":"lan"}]"#),
            "{json}"
        );
        assert!(json.contains(r#""port":18620"#), "{json}");
        assert!(json.contains(r#""boundPort":18621"#), "{json}");
    }

    /// 归类是配对地址的守门员：Tailscale CGNAT 与 RFC1918 之外（TUN 假地址、
    /// link-local、回环、公网）一律丢弃——错的地址进了二维码，用户只会扫出「打不开」。
    #[test]
    fn classify_ip_labels_known_ranges_and_drops_garbage() {
        let c = |s: &str| classify_ip(s.parse().unwrap());
        assert_eq!(c("100.64.0.1"), Some("tailscale"));
        assert_eq!(c("100.127.255.254"), Some("tailscale"));
        assert_eq!(c("192.168.1.5"), Some("lan"));
        assert_eq!(c("10.0.0.2"), Some("lan"));
        assert_eq!(c("172.16.0.1"), Some("lan"));
        // 100.64/10 之外的 100.x 是普通公网,不得冒充 Tailscale。
        assert_eq!(c("100.128.0.1"), None);
        assert_eq!(c("198.18.0.1"), None); // TUN 代理 fake-ip 常用段
        assert_eq!(c("169.254.1.1"), None); // link-local
        assert_eq!(c("127.0.0.1"), None);
        assert_eq!(c("0.0.0.0"), None);
        assert_eq!(c("8.8.8.8"), None); // 公网
        assert_eq!(c("fe80::1"), None); // v6 一律不收
    }

    /// 绑定模式解析（纯函数）：loopback/all 直接给地址；tailscale 模式消费探测结果——
    /// 有 100.x 地址绑它，没有是硬错误（调用方拒绝启动），绝不静默回退 0.0.0.0；
    /// 未知值按 all（旧版无此字段，行为兼容）。tailscale_ipv4 本体走真路由表，不在这里测。
    #[test]
    fn resolve_bind_addr_maps_modes_and_refuses_silent_fallback() {
        let loopback = std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
        let any = std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED);
        let ts: std::net::IpAddr = "100.64.0.7".parse().unwrap();

        assert_eq!(resolve_bind_addr("loopback", None).unwrap(), loopback);
        assert_eq!(resolve_bind_addr("all", None).unwrap(), any);
        assert_eq!(resolve_bind_addr("garbage", None).unwrap(), any);
        assert_eq!(resolve_bind_addr("tailscale", Some(ts)).unwrap(), ts);
        let err = resolve_bind_addr("tailscale", None).unwrap_err();
        assert!(err.contains("Tailscale"), "{err}");
        // 非 tailscale 模式不消费探测结果（传了也忽略）。
        assert_eq!(resolve_bind_addr("all", Some(ts)).unwrap(), any);
        assert_eq!(resolve_bind_addr("loopback", Some(ts)).unwrap(), loopback);
    }

    /// 目录浏览契约:只列目录、藏点开头、按名排序;根列表(空参)给磁盘/根且无 parent。
    #[test]
    fn list_subdirectories_lists_sorted_dirs_and_hides_dotdirs() {
        let base = std::env::temp_dir().join(format!("meowo-lsdir-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("beta")).unwrap();
        std::fs::create_dir_all(base.join("Alpha")).unwrap();
        std::fs::create_dir_all(base.join(".hidden")).unwrap();
        std::fs::write(base.join("file.txt"), b"x").unwrap();

        let l = list_subdirectories_sync(base.to_str()).unwrap();
        let names: Vec<&str> = l.dirs.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["Alpha", "beta"]);
        // 子项 path 可直接作下一跳参数;parent 存在(还没到根)。
        assert!(l.dirs[0].path.ends_with("Alpha"), "{}", l.dirs[0].path);
        assert!(l.parent.is_some());

        let roots = list_subdirectories_sync(None).unwrap();
        assert!(roots.parent.is_none() && !roots.dirs.is_empty());
        assert!(list_subdirectories_sync(Some("::no-such-dir::")).is_err());
        // 「~」展开成用户主目录（手机新建工作区加文件夹的起点）。
        if let Some(home) = meowo_agent::home_dir() {
            let l = list_subdirectories_sync(Some("~")).unwrap();
            assert_eq!(std::path::Path::new(&l.path), dunce::canonicalize(home).unwrap());
        }

        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn remote_consumer_prefix_is_idempotent() {
        assert_eq!(remote_consumer_id("abc"), "remote:abc");
        assert_eq!(remote_consumer_id("remote:abc"), "remote:abc");
    }

    #[test]
    fn file_scope_rejects_escape_and_missing_roots() {
        let dir = std::env::temp_dir().join(format!("meowo-remote-test-{}", std::process::id()));
        let inside = dir.join("ok.png");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&inside, b"x").unwrap();
        let outside =
            std::env::temp_dir().join(format!("meowo-remote-out-{}.png", std::process::id()));
        std::fs::write(&outside, b"x").unwrap();

        let roots = vec![dir.clone()];
        // 界内文件放行。
        assert!(path_within_roots(inside.to_str().unwrap(), &roots).is_some());
        // 界外文件、`..` 逃逸、不存在的 root 一律拒绝。
        assert!(path_within_roots(outside.to_str().unwrap(), &roots).is_none());
        let escape = dir
            .join("..")
            .join(outside.file_name().unwrap().to_str().unwrap());
        assert!(path_within_roots(escape.to_str().unwrap(), &roots).is_none());
        assert!(
            path_within_roots(inside.to_str().unwrap(), &[dir.join("does-not-exist")]).is_none()
        );
        // 目录本身不是文件，不放行。
        assert!(path_within_roots(dir.to_str().unwrap(), &roots).is_none());

        let _ = std::fs::remove_file(&outside);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 带 BOM（或前导空白、XML 声明）的 SVG 也按 image/svg+xml 回：此前只认首字节 `<`，
    /// 带 BOM 的 SVG 落成 application/octet-stream，手机上显示成裂图。
    #[test]
    fn download_name_keeps_chinese_and_quotes_safely() {
        let header = content_disposition("报告 \"v2\".zip");
        assert!(header.starts_with("attachment; filename=\"__ _v2_.zip\""), "{header}");
        assert!(header.ends_with("filename*=UTF-8''%E6%8A%A5%E5%91%8A%20%22v2%22.zip"), "{header}");
        assert_eq!(content_disposition("a.exe"), "attachment; filename=\"a.exe\"; filename*=UTF-8''a.exe");
    }

    #[test]
    fn file_sniff_accepts_svg_with_bom() {
        assert_eq!(sniff_image_ext(b"\xEF\xBB\xBF<svg xmlns='http://www.w3.org/2000/svg'/>"), "svg");
        assert_eq!(sniff_image_ext(b"\xEF\xBB\xBF<?xml version=\"1.0\"?>\n<svg/>"), "svg");
        assert_eq!(sniff_image_ext(b"<svg/>"), "svg");
        assert_eq!(sniff_image_ext(b"\x89PNG\r\n\x1a\n"), "png");
    }

    /// /file 的 UNC 路径在 canonicalize（会发起 SMB 连接）之前拒掉。
    #[test]
    fn file_scope_rejects_unc_before_touching_network() {
        let roots = vec![std::env::temp_dir()];
        for raw in [
            r"\\192.0.2.1\share\a.png",
            "//192.0.2.1/share/a.png",
            r"\\?\UNC\192.0.2.1\share\a.png",
            r"\??\UNC\192.0.2.1\share\a.png",
            r"\??/GLOBALROOT/Device/Mup/192.0.2.1/share/a.png",
        ] {
            let started = std::time::Instant::now();
            assert!(path_within_roots(raw, &roots).is_none());
            assert!(started.elapsed() < std::time::Duration::from_millis(500), "{raw} 碰了网络（{:?}）", started.elapsed());
        }
    }

    /// 验收 #8：手机 /file 能读 Meowo 图片目录，目录里指向外面的符号链接 / junction 被拒。
    #[test]
    fn file_scope_covers_images_dir_and_rejects_links_out() {
        let images = meowo_agent::images::images_root().unwrap();
        assert!(file_scope_roots().contains(&images), "file_scope_roots 应含 ~/.meowo/images");

        let base = std::env::temp_dir().join(format!("meowo-remote-links-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("images");
        std::fs::create_dir_all(root.join("sent")).unwrap();
        std::fs::write(root.join("sent").join("a.png"), b"x").unwrap();
        let outside = base.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("secret.txt"), b"secret").unwrap();
        let roots = vec![root.clone()];
        assert!(path_within_roots(root.join("sent").join("a.png").to_str().unwrap(), &roots).is_some());
        let escape = root.join("sent").join("..").join("..").join("outside").join("secret.txt");
        assert!(path_within_roots(escape.to_str().unwrap(), &roots).is_none());
        // 文件符号链接（Windows 无开发者模式时建不出来，跳过这一段）。
        let link = root.join("sent").join("link.txt");
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(outside.join("secret.txt"), &link).is_ok();
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(outside.join("secret.txt"), &link).is_ok();
        if made {
            assert!(path_within_roots(link.to_str().unwrap(), &roots).is_none());
        }
        // 目录 junction（Windows 普通用户就能建）：必须覆盖到。
        #[cfg(windows)]
        {
            let junction = root.join("sent").join("jn");
            let ok = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(&junction)
                .arg(&outside)
                .output()
                .is_ok_and(|o| o.status.success());
            assert!(ok, "mklink /J 应能建成");
            assert!(path_within_roots(junction.join("secret.txt").to_str().unwrap(), &roots).is_none());
            let _ = std::fs::remove_dir(&junction);
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn static_path_sanitizer_blocks_traversal() {
        assert_eq!(sanitize_static_path("/").as_deref(), Some("mobile.html"));
        assert_eq!(
            sanitize_static_path("/assets/index-abc.js").as_deref(),
            Some("assets/index-abc.js")
        );
        assert_eq!(
            sanitize_static_path("/assets/128x128@2x-B30btFIc.png").as_deref(),
            Some("assets/128x128@2x-B30btFIc.png")
        );
        assert!(sanitize_static_path("/../secret").is_none());
        assert!(sanitize_static_path("/assets/../../x").is_none());
        assert!(sanitize_static_path("/a\\b").is_none());
        assert!(sanitize_static_path("/.hidden").is_none());
        assert!(sanitize_static_path("/a//b").is_none());
        assert!(sanitize_static_path("/C:/Windows/win.ini").is_none());
    }

    #[test]
    fn brotli_negotiation_reads_q_values() {
        assert!(accepts_brotli("gzip, deflate, br"));
        assert!(accepts_brotli("br;q=0.9, gzip"));
        assert!(accepts_brotli("BR"));
        assert!(!accepts_brotli("gzip, deflate"));
        assert!(!accepts_brotli("br;q=0"));
        assert!(!accepts_brotli("br; q=0.0, gzip"));
        assert!(!accepts_brotli("*"));
        assert!(!accepts_brotli(""));
    }

    #[test]
    fn hashed_assets_get_immutable_cache() {
        assert_eq!(
            cache_control_for("assets/ChatWindow-DafP6on7.js"),
            "public, max-age=31536000, immutable"
        );
        assert_eq!(cache_control_for("mobile.html"), "no-cache");
    }

    /// camelCase 契约：参数结构体按 camelCase 逐名匹配，未知键必须报错（deny_unknown_fields
    /// 生效）——snake_case 键静默当缺失曾在 get_live_sessions_page 上造成过游标失效。
    #[test]
    fn rpc_args_deserialize_camel_case_and_deny_unknown() {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct A {
            session_id: i64,
            #[serde(default)]
            full: Option<bool>,
        }
        let ok: A = serde_json::from_str(r#"{"sessionId":7}"#).unwrap();
        assert_eq!(ok.session_id, 7);
        assert_eq!(ok.full, None);
        assert!(serde_json::from_str::<A>(r#"{"session_id":7}"#).is_err());
        assert!(serde_json::from_str::<A>(r#"{"sessionId":7,"extra":1}"#).is_err());
    }

    /// 写操作的目录收口：会话目录的 worktree 放行，旁边一个无关仓库拒绝（手机端不能借「放弃」
    /// 动别的项目）。
    #[test]
    fn git_write_gate_rejects_unrelated_repo() {
        let root = std::env::temp_dir().join(format!("meowo-remote-gate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let git = |dir: &std::path::Path, args: &[&str]| {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        let init = |name: &str| {
            let dir = root.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            git(&dir, &["init", "-q", "-b", "main"]);
            git(
                &dir,
                &[
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "-c",
                    "commit.gpgsign=false",
                    "commit",
                    "-q",
                    "--allow-empty",
                    "-m",
                    "init",
                ],
            );
            dir
        };
        let main = init("main");
        let other = init("other");
        let wt = root.join("main-wt");
        git(
            &main,
            &["worktree", "add", "-q", "-b", "feat", wt.to_str().unwrap()],
        );
        let s = |p: &std::path::Path| p.to_string_lossy().replace('\\', "/");
        assert!(related_repo_gate(&s(&main), &s(&wt)).is_ok());
        assert_eq!(
            related_repo_gate(&s(&main), &s(&other)).unwrap_err(),
            "remote/not_session_dir"
        );
        assert_eq!(
            related_repo_gate(&s(&main), &s(&root)).unwrap_err(),
            "remote/not_session_dir"
        );
        // 老手机页不带 commands 也照样能解析。
        assert!(parse::<GitChangesOverviewArgs>(br#"{"cwd":"C:/w","touched":[]}"#).is_ok());
        assert!(parse::<GitPathsArgs>(br#"{"cwd":"C:/w","paths":[],"force":true}"#).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 参数契约的机制性防护（头注 2026-08-31 反例的兜底）：每条白名单臂一份样例
    /// payload，逐键镜像 api.ts 对应 invoke 的实参对象——含可选/条件包含的键（凡可能
    /// 出现在 payload 的键样例里都有），断言能反序列化进该臂结构体，即「这一发不 400」。
    /// api.ts 加键而桥臂没跟上时，样例按 api.ts 同步更新后本测试即红。白名单新增命令
    /// 在 sample_payload_parse_check 缺样例会撞 `_` 臂失败——样例与命令同生同灭，
    /// 与 every_bridged_command_has_a_dispatch_arm 同思路。
    #[test]
    fn changed_file_listed_only_admits_listed_paths() {
        use meowo_protocol::ipc::GitChangedFileDto;
        let file = |path: &str, status: &str, work: &str| GitChangedFileDto {
            path: path.into(),
            status: status.into(),
            additions: None,
            deletions: None,
            index_status: None,
            worktree_status: Some(work.into()),
            untracked_files: None,
        };
        let summary = [file("src/a.ts", "M", "M"), file("notes.md", "U", "U"), file("merge.txt", "U", "!")];
        assert!(!changed_file_listed(&summary, "merge.txt", true));
        assert!(changed_file_listed(&summary, "src/a.ts", false));
        assert!(changed_file_listed(&summary, "notes.md", true));
        // 读盘分支只认未跟踪条目；清单外的路径（含 ../ 与绝对路径）一律拒。
        assert!(!changed_file_listed(&summary, "src/a.ts", true));
        assert!(!changed_file_listed(&summary, "../secret.txt", true));
        assert!(!changed_file_listed(
            &summary,
            "C:/Users/me/.ssh/id_rsa",
            true
        ));
    }

    /// dispatch 里每个读参数的臂 → 它解析的结构体名（按源码文本扫：`"cmd" =>` 之后第一个
    /// `args!(T)`，下一个臂开始前没出现就算无参臂）。
    fn dispatch_arm_arg_types() -> Vec<(String, String)> {
        let src = include_str!("remote.rs");
        let body = &src[src.find("async fn dispatch(").expect("dispatch 函数")..];
        let body = &body[..body.find("\n}").expect("dispatch 结尾")];
        let mut out = Vec::new();
        let mut current: Option<String> = None;
        for line in body.lines() {
            let t = line.trim_start();
            if let Some(rest) = t.strip_prefix('"') {
                if let Some(end) = rest.find('"') {
                    if rest[end + 1..].trim_start().starts_with("=>") {
                        current = Some(rest[..end].to_string());
                    }
                }
            }
            if let (Some(cmd), Some(pos)) = (current.as_ref(), t.find("args!(")) {
                let ty = &t[pos + 6..];
                let ty = &ty[..ty.find(')').expect("args!( 收尾")];
                out.push((cmd.clone(), ty.to_string()));
                current = None;
            }
        }
        out
    }

    /// api.ts 里 `invoke…("cmd", …)` 这次调用的整段实参文本（括号配平截取）。
    fn api_ts_invoke_args(api: &str, cmd: &str) -> Vec<String> {
        let needle = format!("(\"{cmd}\"");
        let mut out = Vec::new();
        let mut from = 0;
        while let Some(rel) = api[from..].find(&needle) {
            let start = from + rel;
            from = start + needle.len();
            // 只认 invoke 调用点（同一行里 needle 前出现 invoke），排除注释/字符串里的同名词。
            let line_start = api[..start].rfind('\n').map_or(0, |i| i + 1);
            if !api[line_start..start].contains("invoke") {
                continue;
            }
            let mut depth = 0i32;
            let mut end = start;
            for (i, ch) in api[start..].char_indices() {
                match ch {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            end = start + i;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            out.push(api[start + needle.len()..end].to_string());
        }
        out
    }

    /// 桥参数契约的前端那半：api.ts 每个走手机桥、带参数的 invoke 都必须写
    /// `satisfies <该臂结构体名>`（类型由 ts-rs 从 meowo_protocol::bridge 导出），tsc 才会拦多键/少键。
    /// 防的是「新加一个桥臂、api.ts 照旧裸传对象」——那样又回到只能等手机端 400 才发现。
    #[test]
    fn api_ts_bridged_invokes_satisfy_their_arm_args() {
        let api = include_str!("../../src/api.ts");
        let arms = dispatch_arm_arg_types();
        let mut problems = Vec::new();
        for cmd in BRIDGED_COMMANDS {
            let Some((_, ty)) = arms.iter().find(|(c, _)| c == cmd) else {
                continue;
            };
            let calls = api_ts_invoke_args(api, cmd);
            if calls.is_empty() {
                // host_os / file_access_token 不经 api.ts（mobile/transport.ts 直发），不在此列。
                continue;
            }
            let want = format!("satisfies {ty}");
            for args in calls {
                if !args.contains(&want) {
                    problems.push(format!("{cmd}: 缺 `{want}`，实参 = {}", args.trim()));
                }
            }
        }
        assert!(
            problems.is_empty(),
            "api.ts 桥接 invoke 未做类型校验：\n{}",
            problems.join("\n")
        );
    }

    #[test]
    fn every_bridged_command_sample_payload_parses() {
        for cmd in BRIDGED_COMMANDS {
            if let Err(e) = sample_payload_parse_check(cmd) {
                panic!("{cmd} 样例 payload 未通过：{e}");
            }
        }
        // api.ts 多处显式发 null（非缺键，见 :568/:885/:941）——Option 字段必须吃 null。
        assert!(
            parse::<GetLiveSessionsPageArgs>(
                br#"{"filter":"all","search":null,"cwd":null,"beforeLastEventAt":null,"beforeId":null,"limit":50,"includeForeign":null,"includePending":null}"#
            )
            .is_ok()
        );
        assert!(parse::<NewSessionArgs>(
            br#"{"cwd":"C:/repo","provider":"claude","options":null,"extraDirs":null}"#
        )
        .is_ok());
        assert!(parse::<ListSubdirectoriesArgs>(br#"{"path":null}"#).is_ok());
        assert!(
            parse::<AgentChatUiArgs>(br#"{"provider":"claude","cwd":null,"sessionId":null}"#)
                .is_ok()
        );
    }

    /// 单臂样例校验：Ok = 样例能进该臂结构体；Err = 解析失败或缺样例。
    /// 注释行号是样例键的出处（api.ts 的 invoke 调用点；host_os/file_access_token
    /// 不经 api.ts，走 mobile/transport.ts 直发）。无参臂 dispatch 不读载荷，样例 `{}`
    /// 用 IgnoredAny 只是钉死「传 {} 即可」这一事实（空 body 由 parse 归一为 {}）。
    fn sample_payload_parse_check(cmd: &str) -> Result<(), String> {
        match cmd {
            // api.ts:566（getLiveSessionsPage：filter/limit 恒有，search/cwd/游标键恒发、
            // 空值发 null，includeForeign/includePending 恒发）
            "get_live_sessions_page" => parse::<GetLiveSessionsPageArgs>(
                br#"{"filter":"running","search":"fix","cwd":"C:/repo","beforeLastEventAt":1725000000000,"beforeId":42,"limit":50,"includeForeign":false,"includePending":true,"order":"created"}"#,
            )
            .map(|_| ()),
            // api.ts:526
            "search_chat_transcripts" => {
                parse::<SearchChatTranscriptsArgs>(br#"{"query":"login","filter":"all"}"#).map(|_| ())
            }
            // api.ts:946
            "recent_cwds" => parse::<RecentCwdsArgs>(br#"{"limit":8,"includeHidden":true}"#).map(|_| ()),
            "hide_workspace" => parse::<HideWorkspaceArgs>(br#"{"cwd":"C:/repo"}"#).map(|_| ()),
            "pin_workspace" => parse::<PinWorkspaceArgs>(br#"{"cwd":"C:/repo","pinned":true}"#).map(|_| ()),
            // api.ts getSessionAdminPage：五个键恒发，status / updatedBeforeDays 空值发 null。
            "get_session_admin_page" => parse::<GetSessionAdminPageArgs>(
                br#"{"workspaces":["C:/repo"],"status":"open","updatedBeforeDays":7,"page":0,"pageSize":20}"#,
            )
            .map(|_| ()),
            // api.ts:502（gitDiffSummary）
            "git_diff_summary" => parse::<GitDiffSummaryArgs>(br#"{"cwd":"C:/repo"}"#).map(|_| ()),
            // api.ts（getSidebarGitBadges）
            "sidebar_git_badges" => parse::<SidebarGitBadgesArgs>(br#"{"cwds":["C:/repo","C:/repo-wt"]}"#).map(|_| ()),
            // api.ts:507（gitFileDiff）
            "git_file_diff" => parse::<GitFileDiffArgs>(
                br#"{"cwd":"C:/repo-wt","path":"src/a.ts","untracked":false,"staged":true,"sessionCwd":"C:/repo"}"#,
            )
            .map(|_| ()),
            // api.ts（getGitChangesOverview）
            "git_changes_overview" => parse::<GitChangesOverviewArgs>(
                br#"{"cwd":"C:/work","touched":["C:/work/app/src/a.ts"],"commands":["cd ../work-wt && git status"],"detail":"C:/work-wt"}"#,
            )
            .map(|_| ()),
            // api.ts（gitStage / gitUnstage / gitDiscard / gitCommit）
            "git_stage" | "git_unstage" | "git_discard" => parse::<GitPathsArgs>(
                br#"{"cwd":"C:/work-wt","paths":["src/a.ts","new.md"],"sessionCwd":"C:/work"}"#,
            )
            .map(|_| ()),
            // api.ts（getUntrackedDirFiles）
            "git_untracked_dir_files" => parse::<GitDirArgs>(
                br#"{"cwd":"C:/work-wt","path":"target-x/","sessionCwd":"C:/work"}"#,
            )
            .map(|_| ()),
            "git_commit" => parse::<GitCommitArgs>(
                br#"{"cwd":"C:/work-wt","message":"feat: x\n\nbody","all":true,"paths":["a.ts"],"sessionCwd":"C:/work"}"#,
            )
            .map(|_| ()),
            // api.ts（gitPushStart / gitJobStatus / getForgeStatus / ghPrCreate / ghPrMerge）
            "git_push_start" | "git_pull_start" => parse::<GitRepoArgs>(br#"{"cwd":"C:/work-wt","sessionCwd":"C:/work"}"#).map(|_| ()),
            // api.ts（gitSetIdentity / gitDiscardUndo）
            "git_set_identity" => parse::<GitSetIdentityArgs>(
                br#"{"cwd":"C:/work-wt","name":"Ada","email":"ada@example.com","sessionCwd":"C:/work"}"#,
            )
            .map(|_| ()),
            "git_discard_undo" => parse::<GitDiscardUndoArgs>(
                br#"{"cwd":"C:/work-wt","undoId":"discard-1a2b-0","sessionCwd":"C:/work"}"#,
            )
            .map(|_| ()),
            "git_job_status" => parse::<GitJobStatusArgs>(br#"{"jobId":"push-1a2b-0"}"#).map(|_| ()),
            "git_forge_status" => parse::<GitForgeStatusArgs>(
                br#"{"cwd":"C:/work-wt","force":true,"sessionCwd":"C:/work"}"#,
            )
            .map(|_| ()),
            "gh_pr_create" => parse::<GhPrCreateArgs>(
                br#"{"cwd":"C:/work-wt","title":"feat: x","body":"- feat: x","base":"main","draft":false,"sessionCwd":"C:/work"}"#,
            )
            .map(|_| ()),
            // api.ts（forgeChooseRepo）
            "forge_choose_repo" => parse::<ForgeChooseRepoArgs>(
                br#"{"cwd":"C:/work-wt","remote":"upstream","sessionCwd":"C:/work"}"#,
            )
            .map(|_| ()),
            "gh_pr_merge" => parse::<GhPrMergeArgs>(
                br#"{"cwd":"C:/work-wt","number":12,"method":"squash","expectedHeadOid":"a72e75f81e6c99f272c5e963927fcd7ed06fef32","sessionCwd":"C:/work"}"#,
            )
            .map(|_| ()),
            "pr_review" => parse::<PrReviewArgs>(br#"{"cwd":"C:/work-wt","sessionId":42,"sessionCwd":"C:/work"}"#).map(|_| ()),
            "pr_comment" => parse::<PrCommentArgs>(br#"{"cwd":"C:/work-wt","number":12,"body":"looks good","review":true,"sessionCwd":"C:/work"}"#).map(|_| ()),
            "pr_line_comment" => parse::<PrLineCommentArgs>(br#"{"cwd":"C:/work-wt","number":12,"path":"src/a.ts","line":3,"side":"NEW","body":"check this","sessionCwd":"C:/work"}"#).map(|_| ()),
            "pr_monitor_set" => parse::<PrMonitorSetArgs>(br#"{"cwd":"C:/work-wt","sessionId":42,"enabled":true,"key":"acme/repo#12","sessionCwd":"C:/work"}"#).map(|_| ()),
            "pr_monitor_wake" => parse::<PrMonitorWakeArgs>(br#"{"sessionId":42,"monitorKey":"acme/repo#12","eventId":"comment:1"}"#).map(|_| ()),
            // api.ts:451（renameSession：cwd/provider 可 null，sessionId 是 cc_session_id 字符串）
            "rename_session" => parse::<RenameSessionArgs>(
                br#"{"cwd":"C:/repo","sessionId":"cc-abc","title":"renamed","provider":"claude"}"#,
            )
            .map(|_| ()),
            // api.ts moveSessionRank：above/below 可 null（挪到桶的两端）
            "move_session_rank" => parse::<MoveSessionRankArgs>(
                br#"{"sessionId":7,"aboveId":null,"belowId":9}"#,
            )
            .map(|_| ()),
            // api.ts setWorkspaceOrder
            "set_workspace_order" => {
                parse::<SetWorkspaceOrderArgs>(br#"{"order":["C:/repo","D:/other"]}"#).map(|_| ())
            }
            // api.ts setKeepAwake / setPushPaused
            "set_keep_awake" => parse::<SetKeepAwakeArgs>(br#"{"enabled":false}"#).map(|_| ()),
            "set_push_paused" => parse::<SetPushPausedArgs>(br#"{"paused":true}"#).map(|_| ()),
            // api.ts:456
            "set_archived" => {
                parse::<SetArchivedArgs>(br#"{"sessionId":7,"archived":true}"#).map(|_| ())
            }
            // api.ts worktreeStatus / removeSessionWorktree
            "worktree_status" => parse::<WorktreeStatusArgs>(br#"{"sessionId":7}"#).map(|_| ()),
            "remove_session_worktree" => parse::<RemoveSessionWorktreeArgs>(
                br#"{"sessionId":7,"expectedPath":"C:/w/wt","confirmedPids":[]}"#,
            )
            .map(|_| ()),
            // api.ts removeWorktreePath
            "remove_worktree_path" => {
                parse::<RemoveWorktreePathArgs>(br#"{"path":"C:/w/wt","confirmedPids":[]}"#)
                    .map(|_| ())
            }
            // api.ts:390
            "stop_managed_terminal" => {
                parse::<StopManagedTerminalArgs>(br#"{"sessionId":7}"#).map(|_| ())
            }
            // api.ts:182（full/before 可选——undefined 键被 JSON 丢弃，给了就须在结构体内）
            "get_chat_history" => parse::<GetChatHistoryArgs>(
                br#"{"sessionId":7,"offset":0,"full":true,"before":100}"#,
            )
            .map(|_| ()),
            // api.ts chatJournalSnapshot（before 缺省传 null）
            "chat_journal_snapshot" => {
                parse::<ChatJournalSnapshotArgs>(br#"{"sessionId":7,"before":null}"#).map(|_| ())
            }
            "chat_journal_since" => {
                parse::<ChatJournalSinceArgs>(br#"{"sessionId":7,"cursor":12}"#).map(|_| ())
            }
            // api.ts:193
            "get_subagent_transcript" => {
                parse::<GetSubagentTranscriptArgs>(br#"{"sessionId":7,"toolUseId":"tu-1"}"#)
                    .map(|_| ())
            }
            // api.ts probeSubagentStates
            "probe_subagent_states" => {
                parse::<ProbeSubagentStatesArgs>(br#"{"sessionId":7,"toolUseIds":["tu-1"]}"#)
                    .map(|_| ())
            }
            // api.ts:362（since 可选）
            "managed_terminal_snapshot" => {
                parse::<ManagedTerminalSnapshotArgs>(br#"{"sessionId":7,"since":12}"#).map(|_| ())
            }
            // api.ts:368
            "write_managed_terminal" => {
                parse::<WriteManagedTerminalArgs>(br#"{"sessionId":7,"data":"ls\r"}"#).map(|_| ())
            }
            // api.ts:371
            "resize_managed_terminal" | "fit_remote_terminal" => {
                parse::<ResizeManagedTerminalArgs>(br#"{"sessionId":7,"cols":80,"rows":24}"#)
                    .map(|_| ())
            }
            // api.ts:322（options 可选）
            "start_managed_terminal" => parse::<StartManagedTerminalArgs>(
                br#"{"sessionId":7,"cols":80,"rows":24,"options":{"permissionMode":"default"}}"#,
            )
            .map(|_| ()),
            // api.ts:344（options 可选）
            "takeover_managed_terminal" => parse::<TakeoverManagedTerminalArgs>(
                br#"{"sessionId":7,"cols":80,"rows":24,"options":{"permissionMode":"default"}}"#,
            )
            .map(|_| ()),
            // api.ts:339
            "send_background_prompt" => {
                parse::<SendBackgroundPromptArgs>(br#"{"sessionId":7,"text":"go on"}"#).map(|_| ())
            }
            // api.ts sendAcpPrompt / undoChatTurn / stopAcpSession
            "send_acp_prompt" => {
                parse::<SendAcpPromptArgs>(br#"{"sessionId":7,"text":"/compact","attachments":["/tmp/a.png"]}"#).map(|_| ())
            }
            "stop_chat_task" => {
                parse::<StopChatTaskArgs>(br#"{"sessionId":7,"itemId":"claude:tool:t1"}"#).map(|_| ())
            }
            "undo_chat_turn" => {
                parse::<UndoChatTurnArgs>(br#"{"sessionId":7,"turnId":null}"#).map(|_| ())
            }
            "continue_chat_turn" | "takeover_chat_session" => {
                parse::<SessionArg>(br#"{"sessionId":7}"#).map(|_| ())
            }
            "stop_acp_session" => {
                parse::<StopAcpSessionArgs>(br#"{"sessionId":7,"forTerminal":true}"#).map(|_| ())
            }
            // api.ts:355
            "set_session_launch_selection" => parse::<SetSessionLaunchSelectionArgs>(
                br#"{"sessionId":7,"option":"model","choice":"opus"}"#,
            )
            .map(|_| ()),
            // api.ts:428
            "register_approval_consumer" => {
                parse::<RegisterApprovalConsumerArgs>(br#"{"sessionId":7,"consumerId":"c1"}"#)
                    .map(|_| ())
            }
            // api.ts:431
            "unregister_approval_consumer" => {
                parse::<UnregisterApprovalConsumerArgs>(br#"{"consumerId":"c1"}"#).map(|_| ())
            }
            // api.ts:434
            "resolve_pending_approval" => parse::<ResolvePendingApprovalArgs>(
                br#"{"sessionId":7,"requestId":"r1","choice":"allow"}"#,
            )
            .map(|_| ()),
            "respond_runtime_request" => parse::<RespondRuntimeRequestArgs>(
                br#"{"sessionId":7,"requestId":"q1","choice":"pass"}"#,
            )
            .map(|_| ()),
            // api.ts:247
            "save_pasted_attachment" => {
                parse::<SavePastedAttachmentArgs>(br#"{"fileName":"a.png","dataBase64":"aGk="}"#)
                    .map(|_| ())
            }
            // api.ts resolveChatImage：cwd 没有时发 null。
            "resolve_chat_image" => parse::<ResolveChatImageArgs>(
                br#"{"src":"docs/a.png","cwd":null,"sessionId":42}"#,
            )
            .and_then(|a| {
                (a.session_id == Some(42)).then_some(()).ok_or_else(|| "sessionId 没认出来".to_string())
            })
            .and_then(|()| parse::<ResolveChatImageArgs>(br#"{"src":"a.png","cwd":null,"sessionId":null}"#).map(|_| ()))
            .and_then(|()| parse::<ResolveChatImageArgs>(br#"{"src":"a.png"}"#).map(|_| ())),
            "prompt_queue_orphans" => Ok(()),
            "prompt_queue_restore_orphan" => parse::<PromptQueueEntryArgs>(br#"{"sessionId":-1,"id":1}"#).map(|_| ()),
            "delegation_tasks" | "delegation_history" => {
                parse::<SessionArg>(br#"{"sessionId":7}"#).map(|_| ())
            }
            "delegation_act" => parse::<DelegationActArgs>(
                br#"{"sessionId":7,"action":{"id":"a1","dispatchId":"d1","version":1,"kind":"answer","body":"ok","evidence":null}}"#,
            )
            .map(|_| ()),
            "prompt_queue_list" | "prompt_queue_claim_batch" => parse::<SessionArg>(br#"{"sessionId":42}"#).map(|_| ()),
            "prompt_queue_dispatch_chat" => {
                parse::<PromptQueueDispatchChatArgs>(br#"{"sessionId":42,"id":1,"afterInterrupt":false}"#)?;
                parse::<PromptQueueDispatchChatArgs>(br#"{"sessionId":42,"id":null,"afterInterrupt":true}"#).map(|_| ())
            }
            "checkpoint_turns" => parse::<SessionArg>(br#"{"sessionId":42}"#).map(|_| ()),
            "checkpoint_turn_detail" => parse::<CheckpointTurnArgs>(br#"{"sessionId":42,"turn":1}"#).map(|_| ()),
            "checkpoint_file_diff" => parse::<CheckpointFileArgs>(br#"{"sessionId":42,"turn":1,"repoRoot":"C:/repo","path":"src/a.ts"}"#).map(|_| ()),
            "checkpoint_restore" => parse::<CheckpointRestoreArgs>(br#"{"sessionId":42,"turn":1,"phase":"start"}"#).map(|_| ()),
            "checkpoint_undo" => parse::<CheckpointUndoArgs>(br#"{"sessionId":42,"id":1}"#).map(|_| ()),
            "prompt_queue_enqueue" => parse::<PromptQueueEnqueueArgs>(
                br#"{"sessionId":42,"draft":{"prompt":"continue","attachments":[]}}"#,
            ).map(|_| ()),
            "prompt_queue_edit" => parse::<PromptQueueEditArgs>(
                br#"{"sessionId":42,"id":1,"draft":{"prompt":"edited","attachments":[]}}"#,
            ).map(|_| ()),
            "prompt_queue_cancel" | "prompt_queue_claim" | "prompt_queue_retry" => {
                parse::<PromptQueueEntryArgs>(br#"{"sessionId":42,"id":1}"#).map(|_| ())
            }
            "prompt_queue_release" => parse::<SessionArg>(br#"{"sessionId":42}"#).map(|_| ()),
            "prompt_queue_finish" => {
                parse::<PromptQueueFinishArgs>(br#"{"sessionId":42,"id":1,"delivered":true,"claimedAt":123}"#).map(|_| ())
            }
            "prompt_queue_reorder" => {
                parse::<PromptQueueReorderArgs>(br#"{"sessionId":42,"ids":[3,1,2]}"#).map(|_| ())
            }
            // api.ts:810（cwd/sessionId 可 null）
            "agent_chat_ui" => {
                parse::<AgentChatUiArgs>(br#"{"provider":"claude","cwd":"C:/repo","sessionId":7}"#)
                    .map(|_| ())
            }
            // api.ts:818
            "agent_models" => {
                parse::<AgentModelsArgs>(br#"{"provider":"claude","sessionId":41}"#).map(|_| ())
            }
            // api.ts agentModelCatalog（sessionId 可 null）
            "agent_model_catalog" | "model_sources" => {
                parse::<AgentModelCatalogArgs>(br#"{"provider":"kimi","sessionId":41}"#)
                    .and_then(|_| parse::<AgentModelCatalogArgs>(br#"{"provider":"opencode","sessionId":null,"cwd":"C:/repo"}"#))
                    .map(|_| ())
            }
            "switch_session_source" => parse::<SwitchSessionSourceArgs>(
                br#"{"sessionId":5,"provider":"kimi","from":{"id":null,"relay":false},"source":{"id":"work","relay":true},"model":"k3"}"#,
            ).map(|_| ()),
            "switch_session_engine" => parse::<SwitchSessionEngineArgs>(
                br#"{"sessionId":5,"from":"kimi","provider":"codex","source":{"id":"work","relay":true},"model":"gpt","permission":"yolo"}"#,
            )
            .and_then(|_| parse::<SwitchSessionEngineArgs>(br#"{"sessionId":5,"from":"kimi","provider":"codex","source":null,"model":null,"permission":null}"#))
            .and_then(|_| parse::<SwitchSessionEngineArgs>(br#"{"sessionId":5,"from":"kimi","provider":"codex"}"#))
            .map(|_| ()),
            "session_live_settings" => parse::<SessionArg>(br#"{"sessionId":42}"#).map(|_| ()),
            "record_session_settings" => parse::<RecordSessionSettingsArgs>(br#"{"sessionId":42,"model":"kimi-code/k3","modes":{"permission":"manual"}}"#).map(|_| ()),
            "queue_session_settings" => parse::<QueueSessionSettingsArgs>(br#"{"sessionId":42,"request":{"modes":{"work":"plan"},"label":"x"}}"#).map(|_| ()),
            "queued_session_settings" | "take_queued_session_settings" | "cancel_queued_session_settings" => parse::<SessionArg>(br#"{"sessionId":42}"#).map(|_| ()),
            "agent_launch_defaults" => {
                parse::<AgentLaunchDefaultsArgs>(br#"{"provider":"kimi","cwd":null}"#).map(|_| ())
            }
            "agent_dynamic_mode_choices" => {
                parse::<AgentDynamicModeChoicesArgs>(br#"{"provider":"opencode","cwd":"C:/repo"}"#).map(|_| ())
            }
            "apply_session_settings" => parse::<ApplySessionSettingsArgs>(
                br#"{"sessionId":-3,"model":"kimi-code/k3","effort":null,"modes":{"permission":"yolo"},"current":{},"tui":{"idle":true,"composerEmpty":true,"approvalPending":false}}"#,
            )
            .map(|_| ()),
            // api.ts:941（options 可选、extraDirs 恒发——空也发 []，2026-08-31 事故的字段）
            // api.ts forkSession
            "fork_session" => parse::<ForkSessionArgs>(br#"{"sessionId":42,"cols":100,"rows":30}"#).map(|_| ()),
            // 出处：api.ts continueInTerminal
            "continue_in_terminal" => parse::<ContinueInTerminalArgs>(br#"{"sessionId":42,"cols":100,"rows":30}"#).map(|_| ()),
            // api.ts fileMentionCandidates / WorkspaceFileClient
            "preview_open" => parse::<PreviewOpenArgs>(br#"{"sessionId":7,"url":"http://localhost:5173/"}"#).map(|_| ()),
            "file_mention_candidates" => parse::<FileMentionCandidatesArgs>(br#"{"cwd":"C:/repo","query":"src/ma"}"#).map(|_| ()),
            "list_dir_entries" | "read_file_text" | "read_image_preview" => parse::<FilePathArgs>(
                br#"{"cwd":"C:/w/front","rel":"src/a.ts","sessionCwd":"C:/m/workspaces/shop-1"}"#,
            ).map(|_| ()),
            "search_project_files" => parse::<FileSearchArgs>(
                br#"{"cwd":"C:/w/front","query":"needle","sessionCwd":"C:/m/workspaces/shop-1"}"#,
            ).map(|_| ()),
            "lead_task_snapshot" => parse::<LeadTaskSnapshotArgs>(br#"{"cwd":"C:/repo","session":"cc-abc"}"#).map(|_| ()),
            "answer_lead_gate" => parse::<AnswerLeadGateArgs>(br#"{"cwd":"C:/repo","gateId":"B-1","choice":"1","note":"","version":"frozen-v1"}"#)
                .and_then(|_| parse::<AnswerLeadGateArgs>(br#"{"cwd":"C:/repo","gateId":"B-1","choice":"1","note":"","version":null}"#))
                .and_then(|_| parse::<AnswerLeadGateArgs>(br#"{"cwd":"C:/repo","gateId":"B-1","choice":"1","note":""}"#))
                .and_then(|_| parse::<AnswerLeadGateArgs>(br#"{"cwd":"C:/repo","gateId":"B-1","choice":"answers","note":"","answers":[{"question":"q1","choice":"a","text":""}],"checkNotes":null}"#))
                .map(|_| ()),
            "retry_lead_gate_delivery" => parse::<RetryLeadGateDeliveryArgs>(br#"{"cwd":"C:/repo","gateId":"B-1"}"#).map(|_| ()),
            "new_session" => parse::<NewSessionArgs>(
                br#"{"cwd":"C:/repo","provider":"claude","options":{"permissionMode":"default"},"extraDirs":["C:/other"]}"#,
            )
            .and_then(|_| parse::<NewSessionArgs>(br#"{"cwd":"C:/repo","provider":"codex","options":{"model":"shared"},"source":{"id":null,"relay":false}}"#))
            .map(|_| ()),
            // api.ts refreshUsage
            "refresh_usage" => parse::<RefreshUsageArgs>(br#"{"provider":"claude"}"#).map(|_| ()),
            // api.ts listProfiles / sessionsOffActiveProfileCount / applyActiveProfileToSessions
            "list_profiles" | "sessions_off_active_profile_count" | "apply_active_profile_to_sessions" => {
                parse::<ProviderArg>(br#"{"provider":"claude"}"#).map(|_| ())
            }
            // api.ts setActiveProfile（切回默认账号时 id 显式发 null）
            "set_active_profile" => parse::<SetActiveProfileArgs>(br#"{"provider":"claude","id":null}"#)
                .and_then(|_| parse::<SetActiveProfileArgs>(br#"{"provider":"claude","id":"work"}"#))
                .map(|_| ()),
            // api.ts refreshProfileUsage（默认账号 profile 显式发 null）
            "refresh_profile_usage" => {
                parse::<RefreshProfileUsageArgs>(br#"{"provider":"claude","profile":null}"#).map(|_| ())
            }
            // api.ts profileTokenUsage
            "profile_token_usage" => {
                parse::<ProfileTokenUsageArgs>(br#"{"provider":"codex","profile":"work"}"#).map(|_| ())
            }
            // api.ts savedProfileUsage（参数同上）
            "saved_profile_usage" => {
                parse::<RefreshProfileUsageArgs>(br#"{"provider":"claude","profile":"work"}"#).map(|_| ())
            }
            // api.ts:972
            "check_provider_hooks" => {
                parse::<CheckProviderHooksArgs>(br#"{"provider":"claude"}"#).map(|_| ())
            }
            // api.ts repairProviderHooks
            "repair_provider_hooks" => {
                parse::<RepairProviderHooksArgs>(br#"{"provider":"claude"}"#).map(|_| ())
            }
            // workspaces.ts createWorkspace / updateWorkspace
            "workspace_create" => {
                parse::<WorkspaceCreateArgs>(br#"{"name":"fullstack","dirs":["C:/w/a","C:/w/b"]}"#).map(|_| ())
            }
            "workspace_update" => parse::<WorkspaceUpdateArgs>(
                br#"{"hub":"C:/m/workspaces/a-1","name":"fullstack","dirs":["C:/w/a"]}"#,
            )
            .map(|_| ()),
            // api.ts item* 系列命令
            "item_list" => parse::<ItemListArgs>(
                br#"{"workspaceCwd":null,"includeDone":true}"#,
            )
            .and_then(|_| parse::<ItemListArgs>(br#"{"workspaceCwd":"C:/repo","includeDone":false}"#))
            .map(|_| ()),
            "item_get" | "item_delete" => {
                parse::<ItemIdArgs>(br#"{"id":7}"#).map(|_| ())
            }
            "item_create" => parse::<ItemCreateArgs>(
                br#"{"workspaceCwd":"C:/repo","title":"fix timeout","note":"details","attachments":[{"kind":"image","path":"C:/img/a.png","name":"a.png"}]}"#,
            )
            .map(|_| ()),
            "item_update" => parse::<ItemUpdateArgs>(
                br#"{"id":7,"title":"new title","note":null,"plan":"plan","conclusion":null,"attachments":null}"#,
            )
            .map(|_| ()),
            "item_set_done" => parse::<ItemSetDoneArgs>(
                br#"{"id":7,"done":true,"conclusion":"fixed"}"#,
            )
            .map(|_| ()),
            "item_link_session" => parse::<ItemLinkSessionArgs>(
                br#"{"itemId":7,"sessionId":-1,"role":"main","summary":null}"#,
            )
            .map(|_| ()),
            "item_set_ledger_status" => parse::<ItemLedgerStatusArgs>(
                br#"{"itemId":7,"entryId":3,"status":"dropped","note":null}"#,
            )
            .map(|_| ()),
            "item_split_ledger" => parse::<ItemSplitLedgerArgs>(
                br#"{"itemId":7,"entryId":3}"#,
            )
            .map(|_| ()),
            "item_merge" => parse::<ItemMergeArgs>(
                br#"{"targetId":1,"sourceId":2}"#,
            )
            .map(|_| ()),
            "item_save_image" => parse::<ItemSaveImageArgs>(
                br#"{"name":"shot.png","base64":"aGk="}"#,
            )
            .map(|_| ()),
            // api.ts:885（path 键恒发、无参发 null）
            "list_subdirectories" => {
                parse::<ListSubdirectoriesArgs>(br#"{"path":"C:/"}"#).map(|_| ())
            }
            // sessionId 单参臂，共用 SessionArg——出处：api.ts:967 getSessionLineage /
            // :218 refreshSessionModel / :229 refreshSessionTodos / :381 managedTerminalGrid /
            // :365 managedTerminalBinding / :368 managedTerminalPendingLaunch /
            // :331 attachBackgroundSession /
            // :349 sessionLaunchSelections / :421 pendingInteraction /
            // :425 dismissInteractiveQuestion
            "get_session_lineage"
            | "refresh_session_model"
            | "refresh_session_todos"
            | "managed_terminal_grid"
            | "managed_terminal_screen"
            | "managed_terminal_frame"
            | "managed_terminal_painted"
            | "managed_terminal_binding"
            | "managed_terminal_pending_launch"
            | "attach_background_session"
            | "cancel_acp_turn"
            | "reopen_chat_session"
            | "continue_in_origin"
            | "continue_in_chat"
            | "clear_chat_context"
            | "fork_chat_session"
            | "session_launch_selections"
            | "pending_interaction"
            | "dismiss_interactive_question" => {
                parse::<SessionArg>(br#"{"sessionId":7}"#).map(|_| ())
            }
            // 无参臂，dispatch 忽略载荷——出处：api.ts:537 getLiveSessionsCounts /
            // :871 awaitingInteractionSessions / :802 listAgents / :830 getSettings /
            // :926 getAccounts；platform.ts:7 host_os（transport.ts:87 直发 body "{}"）、
            // transport.ts:108 file_access_token（rpc("file_access_token", {})）
            "get_live_sessions_counts"
            | "awaiting_interaction_sessions"
            | "list_agents"
            | "installed_agent_versions"
            | "get_settings"
            | "host_os"
            | "remote_update_status"
            | "remote_update_check"
            | "remote_update_start"
            | "file_access_token"
            | "get_accounts"
            | "forge_accounts"
            | "list_cleanable_worktrees"
            // workspaces.ts refreshWorkspaces：invoke("workspace_list") 不带参数。
            | "delegation_session_links"
            | "workspace_list" => parse::<serde::de::IgnoredAny>(br#"{}"#).map(|_| ()),
            // 白名单新增项必须补样例——落到此臂是样例漏写，不是命令坏了。
            _ => Err(format!("{cmd} 在 sample_payload_parse_check 缺 payload 样例")),
        }
    }
}
