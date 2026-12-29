/// 后端错误消息的展示层映射。Rust 侧的 Err(String) 是中文 sentinel(全量 i18n 需要错误码
/// 重构,工程量与收益不成比——务实路线:高频可见错误在这里做双语与口语化,未命中的原样
/// 显示;英文界面下含汉字的未命中项降级为 "Operation failed: {raw}",不让中文直漏)。
/// 注意:这里的 match 串是与后端约定的 sentinel,改 Rust 文案必须同步改这里。

type ErrorEntry = {
  /** 匹配串:exact 为空时按前缀匹配(带参数的错误,如「同步会话失败：{e}」)。 */
  m: string;
  /** 精确匹配(默认按前缀)。 */
  exact?: boolean;
  /** 子串匹配:后端把 agent id 拼在句首(「claude 的中转地址…」)时前缀够不着,按包含匹配。 */
  anywhere?: boolean;
  /** 非精确匹配时把匹配串之后的原文(通常是「：具体原因」)追加到译文后,不丢排障信息。 */
  tail?: boolean;
  /** 缺省 = 原文照放(原文本就是中文,且句首常带 agent id 等有用前缀,替换反而丢信息)。 */
  zh?: string;
  en: string;
};

/** 按声明顺序匹配:精确项放前、长前缀放短前缀前。导出仅供对账测试(errors.parity.test.ts)。 */
export const ENTRIES: ErrorEntry[] = [
  { m: "delegation/model", zh: "无法沿用原来的模型。请重新安排一个执行者", en: "The original model is unavailable. Reassign the task to a new worker." },
  { m: "delegation/provider", zh: "当前 Agent 与原任务不符。请在原会话中查看任务", en: "The current agent differs from the one used for this task. Open the original session to review it." },
  { m: "delegation/busy", zh: "主会话仍在处理消息。请等本轮结束后重试", en: "The main session is busy. Wait for this turn to finish and try again." },
  { m: "delegation/active", zh: "还有执行者在运行。请等它们结束或停止后再试", en: "Workers are still running. Wait for them to finish or stop them, then try again." },
  { m: "delegation/duplicate", zh: "这件事已经派出，没有重复启动。请在执行者列表中查看", en: "This task already has a worker, so it was not started again. Check the worker list." },
  { m: "delegation/shared_directory", zh: "另一个执行者正在改同一个目录。请等它完成或停止后再发", en: "Another worker is editing the same folder. Wait for it to finish or stop it, then try again." },
  { m: "delegation/ambiguous", zh: "有多个执行者在运行。请指定编号", en: "Several workers are running. Specify a number." },
  { m: "delegation/unknown_task", zh: "没有找到这个编号的执行者。请核对编号后重试", en: "No worker has that number. Check the number and try again." },
  { m: "delegation/readonly", zh: "当前会话只读，执行者无法修改文件", en: "This session is read-only. Workers cannot edit files." },
  { m: "delegation/denied", zh: "没有获得写入批准，执行者没有修改文件", en: "Write access was not approved. The worker made no changes." },
  { m: "delegation/context_limit", zh: "目标、补充和修改要求合计超过 63 KiB，本次内容未发送。请缩短内容，或拆成几件分别派出", en: "The goal, updates and requested changes exceed 63 KiB in total, so this message was not sent. Shorten it or split the work into smaller tasks." },
  { m: "delegation/resume_failed", zh: "未能恢复执行者的会话。请检查原工作目录和账号设置后重试", en: "Could not resume the worker's session. Check the original working directory and account settings, then try again." },
  { m: "delegation/no_submission", zh: "本轮结束，执行者没有交付成果", en: "The worker ended this turn without submitting a result." },
  { m: "delegation/turn_failed", zh: "本轮执行失败。请查看执行者的会话", en: "This turn failed. Check the worker's session for details." },
  { m: "delegation/unsupported", zh: "这个 Agent 不能派出或担任执行者。请改用 Claude Code 或 Codex", en: "This agent cannot start or run as a worker. Use Claude Code or Codex." },
  { m: "delegation/unavailable", zh: "暂时不能派出执行者。请检查会话状态后重试", en: "Workers are unavailable right now. Check the session and try again." },
  { m: "delegation/profile", zh: "当前账号与执行者的账号不符。请切回原账号后重试", en: "This worker uses a different account. Switch back to that account and try again." },
  { m: "delegation/sandbox", zh: "执行者的权限与设置不符。请检查沙箱设置后重试", en: "The worker's permissions do not match its settings. Check the sandbox settings and try again." },
  { m: "delegation/config", zh: "当前配置不能启动执行者。请检查账号和模型设置", en: "A worker cannot start with this configuration. Check your account and model settings." },
  { m: "delegation/locked", zh: "暂时无法操作。请等待任务状态更新", en: "Action unavailable. Wait for the task status to update." },
  { m: "delegation/invalid", zh: "派出的内容有误。请检查后重试", en: "Invalid worker request. Check it and try again." },
  { m: "delegation/conflict", zh: "任务状态已变更。请核对最新进度后重试", en: "The task has changed. Check its current status and try again." },
  { m: "chat/task_not_running", zh: "它已经结束，或者还没有开始运行，没有停止", en: "It has already ended or has not started yet, so nothing was stopped." },
  { m: "chat/task_stop_unsupported", zh: "这个 Agent 不支持单独停止。可以中断整个回合", en: "This agent cannot stop a single task. You can interrupt the whole turn instead." },
  { m: "chat/waiting_for_answer", exact: true, zh: "当前正在等待审批或回答问题，请先处理或停止后再发送", en: "Waiting for a permission or question answer. Respond or stop first before sending." },
  { m: "delegation/failed", zh: "操作未成功。请查看任务状态后重试", en: "The action failed. Check the task status and try again." },
  { m: "lead/note_waiter_needs_approval", exact: true, zh: "非自动档下，每张关卡可能要在终端批准一次等待命令", en: "Outside Auto mode, you may need to approve the wait command in the terminal once per gate." },
  { m: "lead/gate_ambiguous", exact: true, zh: "多个任务用了同一个关卡编号，回答没有送出。请让 Agent 改用不同的编号", en: "Several tasks use the same gate ID, so the answer wasn't sent. Ask the agent to use different IDs." },
  // OpenCode 原生 TUI 续跑（lead_native/opencode_http.rs）：答复已保存，经本机服务投递失败，可重试。
  { m: "lead/opencode_http_unauthorized", exact: true, zh: "回答已保存，但没能送到 OpenCode。重新打开会话后再试", en: "Answer saved, but it couldn't reach OpenCode. Reopen the session and try again." },
  { m: "lead/native_session_missing", exact: true, zh: "回答已保存，但 OpenCode 里找不到这个会话。打开会话发一条消息即可继续", en: "Answer saved, but OpenCode can't find this session. Open the session and send a message to continue." },
  // 关卡归属是子代理会话，沿父链找不到主会话（父会话被删或数据成环）：重试没用，要人看。
  // 端口上的服务不是 Meowo 带密码起的那个 TUI（端口被别的程序抢了，做空 L4）：不投递，重开会话会换端口。
  { m: "lead/opencode_http_identity", exact: true, zh: "回答已保存，但没能连上这个会话的 OpenCode。重新打开会话后再试", en: "Answer saved, but Meowo couldn't connect to OpenCode for this session. Reopen the session and try again." },
  { m: "lead/opencode_parent_unresolved", exact: true, zh: "回答已保存。找不到子任务所属的主会话，请打开主会话发一条消息继续", en: "Answer saved. The main session for this subtask was not found. Open it and send a message to continue." },
  { m: "queue/not_editable", exact: true, zh: "这条消息已开始交给 Agent，不能再编辑", en: "This message is already being handed to the agent and can no longer be edited" },
  { m: "attachment/storage_full", exact: true, zh: "附件目录已满。请清理不用的文件后重试", en: "Attachment storage is full. Remove unused files and try again." },
  { m: "queue/not_cancellable", exact: true, zh: "这条消息已开始交给 Agent，不能取消", en: "This message is already being handed to the agent and can no longer be canceled" },
  // 拖拽排序时有一条刚被领走或取消：整批不动，列表随即刷新成最新顺序。
  { m: "queue/not_reorderable", exact: true, zh: "有消息刚交给 Agent 或被取消，顺序没有调整", en: "A message was just handed to the agent or canceled, so the order was not changed" },
  { m: "queue/empty", exact: true, zh: "消息和附件都为空，没有加入队列", en: "The message and attachments are empty, so nothing was queued" },
  { m: "queue/draft_invalid", exact: true, zh: "排队的这条消息已损坏，没有交给 Agent。请重新输入后发送", en: "This queued message is damaged and wasn't handed to the agent. Type it again and send" },
  { m: "checkpoint/session_running", exact: true, zh: "回合还在运行，等它结束后再恢复文件", en: "This turn is still running. Wait for it to finish before restoring files." },
  { m: "checkpoint/not_ready", exact: true, zh: "这个回合还没有可恢复的完整快照", en: "This turn does not have a complete snapshot to restore" },
  { m: "checkpoint/repo_changed", exact: true, zh: "这个仓库的位置变了，没有恢复它的文件", en: "This repository has moved, so its files weren't restored" },
  { m: "checkpoint/not_finished", exact: true, zh: "回合还没结束，快照尚不完整", en: "The turn is still running and its snapshot is incomplete" },
  { m: "checkpoint/path_outside", exact: true, zh: "快照里有仓库以外的路径，为安全起见没有恢复", en: "The snapshot includes paths outside the repository, so nothing was restored for safety" },
  { m: "pr/empty_comment", exact: true, zh: "评论内容为空", en: "The comment is empty" },
  { m: "pr/invalid_line", exact: true, zh: "这个 diff 行不能评论", en: "This diff line cannot be commented on" },
  { m: "pr/not_found", exact: true, zh: "没有找到这个 PR", en: "The pull request was not found" },
  { m: "pr/event_not_found", exact: true, zh: "当前会话里找不到这条 PR 动态", en: "This PR update isn't in the current session" },
  { m: "pr/monitor_not_found", exact: true, zh: "当前会话没有在监控这个 PR", en: "The current session isn't monitoring this PR" },
  // 事项（主线）命令错误（src-tauri/src/items.rs）。
  { m: "item/workspace_required", exact: true, zh: "请先选一个工作区", en: "Choose a workspace first" },
  { m: "item/title_empty", exact: true, zh: "请先写清事项标题", en: "Enter a title for this item" },
  { m: "item/not_found", exact: true, zh: "找不到这条事项，可能已被删除或合并", en: "This item wasn't found. It may have been deleted or merged" },
  { m: "item/merge_same", exact: true, zh: "不能把事项和它自己合并", en: "Cannot merge an item into itself" },
  { m: "item/invalid_image", exact: true, zh: "图片格式无法识别或已损坏", en: "The image couldn't be read or is damaged" },
  { m: "item/store_failed", zh: "保存事项失败", en: "Failed to save item", tail: true },
  // 会话里切模型 / 模式（任务 20261114-tui-model-switch，src-tauri/src/session_settings.rs 与 lead_native 两个服务模块）。
  { m: "settings/current_unknown", exact: true, zh: "无法确认会话当前的模式，没有切换。打开模式菜单后再试", en: "Couldn't confirm the session's current mode, so nothing was switched. Open the mode menu and try again" },
  { m: "settings/composer_not_empty", exact: true, zh: "终端输入框里有未发送的内容，没有切换", en: "The terminal input box has unsent text, so nothing was switched" },
  { m: "settings/server_unreachable", exact: true, zh: "暂时连不上这个会话，没有切换。稍后再试", en: "Couldn't reach the session, so nothing was switched. Try again in a moment" },
  { m: "settings/lead_waiting", exact: true, zh: "Lead 正在等待关卡回答，回答后的那一轮结束时自动切换", en: "Lead is waiting for a gate answer. It will switch after the turn that follows your answer" },
  { m: "settings/applies_on_open", exact: true, zh: "会话没有在运行，下次打开时自动切换", en: "The session isn't running. It will switch the next time it opens" },
  { m: "settings/busy_now", exact: true, zh: "会话刚开始处理任务，空闲后自动切换", en: "The session just started working. It will switch once it's idle" },
  { m: "settings/background_busy", exact: true, zh: "后台子任务还在运行，结束后自动切换", en: "Background subtasks are still running. It will switch once they finish" },
  { m: "terminal/chat_session_live", exact: true, zh: "这条会话正在对话中运行，没有另外打开终端。要在终端里使用，请点「在终端中继续」", en: "This session is running in chat, so no terminal was opened. To use it in a terminal, choose Continue in terminal" },
  { m: "terminal/restart_stuck", exact: true, zh: "当前会话没能结束，没有切换。稍后再试", en: "The current session didn't stop, so nothing was switched. Try again in a moment" },
  { m: "terminal/resume_unconfirmed", exact: true, zh: "暂时无法确认会话是否已启动，已保留原设置", en: "Session startup couldn't be confirmed. Your settings were kept" },
  { m: "lead/opencode_choice_reverted", exact: true, zh: "OpenCode 没选中这个模型，已切回原来的", en: "OpenCode didn't pick that model, so it was switched back" },
  { m: "lead/opencode_choice_mismatch", exact: true, zh: "OpenCode 没选中这个模型，也没能切回原来的", en: "OpenCode didn't pick that model and couldn't switch back" },
  // 发消息前写设置被拒（acp/unapplied.rs）：消息没有发出，原话接在后面。
  { m: "settings/model_not_applied", tail: true, zh: "模型没有切换成功，消息没有发出。请重试或换一个模型", en: "The model wasn't switched, so the message wasn't sent. Try again or choose another model" },
  { m: "settings/mode_not_applied", tail: true, zh: "权限或计划模式没有切换成功，消息没有发出。请重试", en: "The permission or plan mode wasn't switched, so the message wasn't sent. Try again" },
  // 对话里换账号（terminal/source.rs）。
  { m: "settings/model_source_unavailable", exact: true, zh: "这个账号暂时不可用。请检查账号设置后重试", en: "This account is unavailable. Check its settings and try again" },
  { m: "settings/source_busy", exact: true, zh: "会话正在处理任务，没有切换。请等任务结束后重试", en: "The session is busy, so nothing was switched. Try again when it finishes" },
  { m: "settings/engine_permission", exact: true, zh: "这个 Agent 无法在修改文件前请求批准，没有切换。请先放宽当前会话的权限", en: "This agent can't ask before it edits files, so nothing was switched. Loosen this session's permissions first" },
  { m: "settings/source_missing_history", exact: true, zh: "没能读取完整的对话记录，仍在使用原账号", en: "The full conversation couldn't be read. You're still on the original account" },
  { m: "settings/source_restored", exact: true, zh: "没有切换成功，已恢复原账号。请检查目标账号的设置", en: "The switch didn't work, and the original account was restored. Check the other account's settings" },
  { m: "settings/source_restore_failed", exact: true, zh: "没有切换成功，会话也已断开。请重新打开会话", en: "The switch didn't work and the session disconnected. Reopen the session" },
  { m: "settings/model_unknown", exact: true, zh: "清单里没有这个模型，请重新打开菜单", en: "That model isn't in the list. Reopen the menu" },
  { m: "settings/mode_unknown", exact: true, zh: "这个模式不在可选范围内", en: "That mode isn't available" },
  { m: "settings/mode_launch_only", exact: true, zh: "这一项只能在新建会话时选", en: "This can only be chosen when starting a session" },
  { m: "settings/unsupported", exact: true, zh: "这个 Agent 不支持在对话里切换", en: "This agent can't switch here" },
  { m: "settings/session_gone", exact: true, zh: "会话状态已变化，没有切换。请重新打开会话后再试", en: "The session changed state, so nothing was switched. Reopen it and try again" },
  { m: "settings/server_not_ready", exact: true, zh: "会话还在启动，就绪后自动切换", en: "The session is still starting. It will switch once it's ready" },
  { m: "lead/codex_model_unknown", exact: true, zh: "Codex 不认这个模型", en: "Codex doesn't recognize that model" },
  { m: "lead/codex_settings_invalid", exact: true, zh: "Codex 不接受这组设置", en: "Codex rejected these settings" },
  { m: "lead/codex_queue_failed", exact: true, zh: "Codex 没能把这条消息加入队列，请稍后重试", en: "Codex couldn't queue this message. Try again shortly" },
  { m: "lead/opencode_tui_not_ready", exact: true, zh: "OpenCode 终端还没就绪，稍后再切", en: "OpenCode isn't ready yet. Try again shortly" },
  { m: "lead/opencode_busy", exact: true, zh: "OpenCode 正在回答，这一轮结束后再切", en: "OpenCode is replying. Switch after this turn" },
  { m: "lead/opencode_composer_not_empty", exact: true, zh: "OpenCode 输入框里有未发送的草稿，没有切换", en: "OpenCode's input box has an unsent draft, so nothing was switched" },
  { m: "lead/opencode_approval_pending", exact: true, zh: "OpenCode 有待处理的确认，处理后再切", en: "OpenCode has a pending prompt. Handle it first" },
  { m: "lead/opencode_dialog_open", exact: true, zh: "OpenCode 正开着另一个对话框，没有切换。对话框关闭后再试", en: "Another OpenCode dialog is open, so nothing was switched. Try again after it closes" },
  { m: "lead/opencode_dialog_not_open", exact: true, zh: "OpenCode 的选择框没弹出来，未做改动", en: "OpenCode's picker didn't open. Nothing changed" },
  { m: "lead/opencode_dialog_lost", exact: true, zh: "OpenCode 的选择框中途关了，请再试", en: "OpenCode's picker closed midway. Try again" },
  { m: "lead/opencode_choice_not_found", exact: true, zh: "OpenCode 选择框里没找到这一项", en: "That item wasn't found in OpenCode's picker" },
  { m: "lead/opencode_switch_invalid", exact: true, zh: "这个名称无法在 OpenCode 里选择，没有切换。请从菜单重新选择", en: "That name can't be selected in OpenCode, so nothing was switched. Choose again from the menu" },
  { m: "lead/opencode_", zh: "回答已保存；暂时连不上 OpenCode 本机服务，稍后会自动重试，也可点重试", en: "Answer saved. The local OpenCode service is unreachable for now; it will retry automatically, or you can retry." },
  { m: "session/incomplete-history", exact: true, zh: "这条会话缺少部分历史记录。请切回原账号再试", en: "Part of this conversation’s history is missing. Switch back to the original account and try again." },
  { m: "session/provider-mismatch", exact: true, zh: "Codex 未能使用所选账号恢复会话。请检查账号配置后重试", en: "Codex couldn’t resume this conversation with the selected account. Check your account settings and try again." },
  // 已停用的「Meowo 托管」会话没绑定原生 id，没有可恢复的 CLI 会话（managed_terminal.rs start_managed_terminal）。
  { m: "session/managed_retired_unbound", exact: true, zh: "这类会话已停止支持，也没有可接续的 CLI 会话。可以查看记录，或新建会话", en: "This session type is no longer supported and has no CLI session to continue. You can view its history or start a new session" },
  { m: "lead/owner_not_managed", exact: true, zh: "无法自动送达，请回到原会话发一句话继续", en: "Automatic delivery is unavailable. Send a message in the original session to continue." },
  { m: "lead/shared_profile", exact: true, zh: "此账号共用默认目录，无法单独安装 Lead", en: "This account shares the default directory. Lead cannot be installed separately." },
  { m: "lead/owner_invalid", exact: true, zh: "回答已保留，但无法确认这个关卡属于哪个会话。在对应的会话里发一句话即可继续", en: "Your answer was kept, but Meowo couldn't tell which session this gate belongs to. Send any message in that session to continue." },
  { m: "lead/codex_server_unreachable", exact: true, zh: "暂时连不上 Codex，稍后自动重试", en: "Can't reach Codex right now. Retrying soon." },
  { m: "lead/codex_server_auth", exact: true, zh: "Codex 拒绝了连接，请重新打开会话", en: "Codex refused the connection. Reopen the session." },
  { m: "lead/codex_server_rejected", exact: true, zh: "Codex 拒绝了这条排队消息", en: "Codex rejected the queued message." },
  { m: "lead/codex_server_timeout", exact: true, zh: "Codex 响应超时，稍后自动重试", en: "Codex took too long to respond. Retrying soon." },
  { m: "lead/codex_server_closed", exact: true, zh: "与 Codex 的连接断开了，稍后自动重试", en: "The connection to Codex dropped. Retrying soon." },
  { m: "lead/codex_server_protocol", exact: true, zh: "Codex 返回的内容无法识别，请重新打开会话后再试", en: "Codex sent a response Meowo couldn't read. Reopen the session and try again." },
  // 不做离线续跑：会话开着但还没法安全投递时的等待原因（codex_app_server.rs waiting）。
  { m: "lead/codex_tui_not_connected", exact: true, zh: "Codex 终端还没连上，连上后自动送达", en: "Codex in the terminal hasn't connected yet. The answer will be delivered once it does." },
  { m: "lead/codex_thread_not_open", exact: true, zh: "Codex 终端不在这个对话，切回后自动送达", en: "Codex in the terminal is on a different conversation. The answer will be delivered when you switch back." },
  { m: "lead/codex_delivery_uncertain", exact: true, zh: "回答可能已经送达。先查看会话，确认 Codex 没有收到再重试", en: "The answer may already have been delivered. Check the session, and retry only if Codex didn't get it." },
  // ── 远程桥(手机端) ──
  // 7M-7：远程传输层的错误此前是硬编码中文串、直接上屏，既不进这张表也不双语。
  // 改成 `remote/<code>` 结构化 reason（与后端「模块/代码」同规），文案落回这里。
  // 不说「正在重试」：轮询会自己重试，但发消息等一次性请求超时就是失败了，那样说是误导。
  { m: "remote/timeout", exact: true, zh: "连不上桌面端，请求超时", en: "Couldn't reach the desktop app. The request timed out." },
  { m: "remote/unreachable", exact: true, zh: "直连中断，请重新连接", en: "P2P connection lost. Please reconnect." },
  { m: "remote/http_413", exact: true, zh: "内容超过直连大小限制，请改用局域网或 Tailscale", en: "This exceeds the P2P size limit. Use LAN or Tailscale." },
  { m: "preview/direct", exact: true, zh: "预览本机网页请通过局域网或 Tailscale 连接", en: "Connect over LAN or Tailscale to preview local sites." },
  // 远程桥 git 只读命令的收口（remote.rs ensure_session_dir / 改动清单校验）。
  { m: "remote/not_session_dir", exact: true, zh: "只能查看会话目录里的改动", en: "Only changes in the session folder can be viewed" },
  // 手机预览（remote_preview.rs）：点对话里的本机链接打不开时，就地显示在链接后面。
  { m: "preview/not_listening", exact: true, zh: "预览还没启动：电脑上这个端口现在没有程序在监听", en: "The preview isn't running: nothing is listening on that port on your computer" },
  { m: "preview/not_session", exact: true, zh: "这个端口上的程序不是本会话启动的，所以不能在手机上打开。请让 Agent 用自己的后台运行功能重新启动 dev server", en: "The program on that port wasn't started by this session, so it can't be opened on your phone. Ask the agent to restart the dev server with its own background-run feature" },
  { m: "preview/owner_unknown", exact: true, zh: "查不到这个端口是谁开的，没有打开", en: "Couldn't tell which program owns that port, so it wasn't opened" },
  { m: "preview/disabled", exact: true, zh: "手机预览已在电脑的设置里关掉", en: "Phone preview is turned off in the desktop settings" },
  { m: "preview/remote_off", exact: true, zh: "电脑上的远程访问没开", en: "Remote access is off on your computer" },
  { m: "preview/loopback_bind", exact: true, zh: "远程访问只监听本机，手机连不到预览端口。在电脑设置里把监听改成局域网或 Tailscale", en: "Remote access only listens on this computer, so your phone can't reach the preview. Switch it to LAN or Tailscale in the desktop settings" },
  { m: "preview/hostname", exact: true, zh: "手机是用主机名连的 Meowo，预览要用 IP：在电脑设置里扫二维码重新连一次", en: "Your phone reached Meowo by hostname, but the preview needs an IP address. Scan the QR code in the desktop settings to reconnect" },
  { m: "preview/https", exact: true, zh: "暂不支持 https 的本机地址", en: "Local https addresses aren't supported yet" },
  { m: "preview/not_local", exact: true, zh: "这不是电脑上的本机地址", en: "That isn't a local address on your computer" },
  { m: "preview/bad_url", exact: true, zh: "链接格式不对", en: "That link isn't valid" },
  { m: "preview/bind_failed", exact: true, zh: "电脑上开不了预览端口", en: "Couldn't open a preview port on your computer" },
  { m: "remote/not_changed_file", exact: true, zh: "这个文件不在改动列表里", en: "This file is not in the change list" },
  { m: "remote/unauthorized", exact: true, zh: "配对已失效，请重新扫码", en: "Pairing expired; scan the code again" },
  { m: "remote/not_json", exact: true, zh: "响应异常，网络可能被中间设备拦截", en: "Unexpected response; the network may be intercepting requests" },
  // tail：状态码与命令名是排障的全部线索，译文吞掉它等于比改前更难查（复核指出）。
  { m: "remote/bad_payload", tail: true, zh: "手机端的请求格式不对，操作没有完成", en: "The phone sent a request in the wrong format, so the action didn't run" },
  // 桥自身（remote.rs）产生的 reason，与上面前端侧的同一命名空间。
  { m: "remote/unknown_command", exact: true, zh: "这个操作在手机端不可用", en: "This action isn't available from the phone" },
  { m: "remote/not_ready", exact: true, zh: "远程服务还没就绪，请稍后重试", en: "The remote service isn't ready yet; try again shortly" },
  { m: "remote/bad_args", tail: true, zh: "电脑端无法识别手机端的请求，操作没有完成", en: "The desktop app couldn't read the phone's request, so the action didn't run" },
  { m: "remote/http_", tail: true, zh: "远程请求失败", en: "Remote request failed" },
  // 远程服务启动时绑定端口失败（remote.rs serve）。占用多半是另一个 Meowo 实例开着远程。
  { m: "remote/port_in_use", exact: true, zh: "端口被其它程序占用，换个端口或关掉占用它的程序", en: "The port is in use; pick another or close the program using it" },
  // 「更改」面板的 git 写操作（git.rs git_stage / git_unstage / git_discard / git_commit）。
  { m: "git/locked", exact: true, zh: "另一个 git 操作正在进行（可能是 Agent 在操作），稍后再试", en: "Another git operation is in progress (possibly the agent's). Try again shortly." },
  // walkthrough P-1（2026-11-12）：这两条以前叫人「先在终端里运行 git config」「在终端或编辑器里解决」，
  // 面板里没有出路。现在面板在错误旁给按钮（设置身份 / 交给 agent），文案只说原因。
  { m: "git/identity", exact: true, zh: "还没配置 git 用户名和邮箱", en: "Git user name and email aren't set" },
  // 设置 › 代码托管 › Git 的提交身份（git_tool.rs）。git 拒了的原话接在后面（tail）。
  { m: "git/name_empty", exact: true, zh: "名字不能为空", en: "Enter a name" },
  { m: "git/name_invalid", exact: true, zh: "名字不能有换行或尖括号，最长 200 个字", en: "The name can't contain line breaks or angle brackets, and must be at most 200 characters" },
  { m: "git/email_empty", exact: true, zh: "邮箱不能为空", en: "Enter an email" },
  { m: "git/email_invalid", exact: true, zh: "邮箱格式不对", en: "The email doesn't look right" },
  { m: "git/config_failed", tail: true, zh: "没能把名字和邮箱写进 git 全局配置", en: "Couldn't save the name and email to Git's global config" },
  { m: "forge/unknown_host", exact: true, zh: "无法识别这个远端的代码托管平台，请在设置里添加这台主机的账号", en: "This remote's code hosting service isn't recognized. Add an account for its host in Settings." },
  { m: "git/identity_invalid", exact: true, zh: "名字或邮箱格式不对", en: "The name or email doesn't look right" },
  { m: "git/conflict", exact: true, zh: "有未解决的合并冲突，解决后才能提交", en: "There are unresolved merge conflicts. Resolve them before committing." },
  { m: "git/nothing_to_commit", exact: true, zh: "没有可提交的更改", en: "Nothing to commit" },
  { m: "git/empty_message", exact: true, zh: "请填写提交信息", en: "Enter a commit message" },
  // 列表 5 秒自己重拉，不叫人「刷新」（walkthrough 共性：不许出现让用户刷新的文案）。
  { m: "git/not_in_changes", exact: true, zh: "文件已不在更改列表里", en: "The file is no longer in the change list" },
  // 放弃的撤销（git.rs undo_discard，walkthrough P-5）。
  { m: "git/backup_failed", tail: true, zh: "没能备份改动，没有放弃", en: "Couldn't back up the changes, so nothing was discarded" },
  // 恢复到一半失败（git.rs discard_with_ops）：后面还跟着撤销号和原因，SourceControl 拆开后各自翻译，
  // 这里只出主句，不带 tail（tail 会把撤销号露给用户）。做空第一轮 #1，2026-11-12。
  { m: "git/discard_partial", zh: "只放弃了一部分。", en: "Only some changes were discarded." },
  { m: "git/undo_changed", exact: true, zh: "文件之后又改过，没有撤销", en: "The files changed since, so nothing was undone" },
  { m: "git/undo_expired", exact: true, zh: "撤销已过期", en: "This undo has expired" },
  // 放弃更改时未跟踪文件进回收站失败（git.rs trash_to_recycle_bin）。文件原样保留、不会永久删。
  { m: "git/trash_failed", tail: true, zh: "没能移到回收站，文件已保留", en: "Couldn't move the file to the trash. It was kept." },
  // 整目录放弃（折叠的未跟踪目录，git.rs untracked_dir_to_trash）：里面有链接或嵌套仓库就不动。
  { m: "git/dir_has_links", exact: true, zh: "目录里有链接，没有放弃", en: "The folder contains links, so nothing was discarded." },
  { m: "git/dir_has_repo", exact: true, zh: "目录里有另一个仓库，没有放弃", en: "The folder contains another repository, so nothing was discarded." },
  { m: "git/failed", tail: true, zh: "git 操作失败", en: "Git operation failed" },
  // 推送 / 开 PR / 合并（forge.rs）。原因码之后的原文（钩子输出、服务器原话）带上，排障要用。
  { m: "git/no_remote", exact: true, zh: "这个仓库还没有设置远端，无法推送", en: "This repository has no remote, so it can't be pushed" },
  { m: "git/detached", exact: true, zh: "当前不在任何分支上，无法推送。请先切换到一个分支", en: "You're not on a branch, so there's nothing to push. Switch to a branch first" },
  { m: "git/push_auth", exact: true, zh: "推送认证失败。请到「设置 › 集成」或系统凭据管理器检查凭据", en: "Push failed to sign in. Check your credentials in Settings › Integrations or your system credential manager" },
  { m: "git/push_rejected", exact: true, zh: "远端有新提交，先拉取再推", en: "The remote has new commits. Pull first." },
  { m: "git/push_protected", tail: true, zh: "分支受保护，推送被拒", en: "The branch is protected. Push rejected." },
  { m: "git/push_hook", tail: true, zh: "推送钩子没通过", en: "A pre-push hook failed" },
  { m: "git/push_timeout", exact: true, zh: "推送超时", en: "Push timed out" },
  { m: "git/push_network", exact: true, zh: "连不上远端，检查网络", en: "Can't reach the remote. Check the network." },
  { m: "git/push_failed", tail: true, zh: "推送失败", en: "Push failed" },
  { m: "git/job_not_found", exact: true, zh: "结果已过期，列表会自己更新", en: "The result expired. The list updates on its own." },
  // 拉取（forge.rs pull_with，推送被拒后的「拉取并重试」）。冲突与会覆盖改动时仓库原样不动，文案写明。
  { m: "git/pull_conflict", exact: true, zh: "远端改动和本地冲突，没有合并", en: "Remote changes conflict with yours. Nothing was merged." },
  { m: "git/pull_dirty", exact: true, zh: "未提交的改动会被覆盖，没有拉取", en: "Uncommitted changes would be overwritten. Nothing was pulled." },
  { m: "git/pull_no_branch", exact: true, zh: "远端没有这个分支", en: "The remote doesn't have this branch" },
  { m: "git/pull_auth", exact: true, zh: "拉取认证失败。请到「设置 › 集成」或系统凭据管理器检查凭据", en: "Pull failed to sign in. Check your credentials in Settings › Integrations or your system credential manager" },
  { m: "git/pull_network", exact: true, zh: "连不上远端，检查网络", en: "Can't reach the remote. Check the network." },
  { m: "git/pull_timeout", exact: true, zh: "拉取超时", en: "Pull timed out" },
  { m: "git/pull_failed", tail: true, zh: "拉取失败", en: "Pull failed" },
  { m: "gh/not_authed", exact: true, zh: "还没有登录代码托管平台，或登录已失效。请到「设置 › 集成」重新登录", en: "You're not signed in to the hosting service, or the sign-in expired. Sign in again in Settings › Integrations" },
  { m: "gh/checks_failed", exact: true, zh: "CI 有失败，不能合并", en: "CI failed. Can't merge." },
  { m: "gh/checks_pending", exact: true, zh: "检查还没完成，稍后再试", en: "Checks aren't done yet. Try again shortly." },
  // Gitea 冲突、仍在检查、检查出错都回同一句 405，分不清（forge/gitea.rs）。后面跟 PR 链接，面板给网页入口。
  { m: "forge/not_mergeable", zh: "平台判定暂时不能合并（可能有冲突或仍在检查），请到网页查看", en: "The service can't merge this right now (there may be conflicts, or checks are still running). Check it on the website." },
  { m: "gh/merge_conflict", zh: "有冲突，去网页处理", en: "There are conflicts. Resolve them on the website." },
  { m: "gh/head_changed", exact: true, zh: "PR 有新的提交，请先查看再合并", en: "The PR has new commits. Review them before merging." },
  { m: "gh/method_not_allowed", exact: true, zh: "仓库不允许这种合并方式", en: "This repository doesn't allow that merge method" },
  { m: "gh/review_required", exact: true, zh: "还需要审核通过才能合并", en: "An approving review is required first" },
  { m: "gh/merge_blocked", tail: true, zh: "托管平台拒绝了合并", en: "The hosting service blocked the merge" },
  { m: "gh/pr_exists", zh: "这个分支已经有 PR 了", en: "This branch already has a PR" },
  { m: "gh/ambiguous_repo", exact: true, zh: "有多个 GitHub 远端，先选仓库", en: "Several GitHub remotes. Choose a repository first." },
  { m: "gh/failed", tail: true, zh: "PR 操作失败", en: "Pull request action failed" },
  // ── 代码托管账号与各平台接口（forge_accounts.rs、forge/http.rs、forge/*.rs）──
  { m: "forge/no_account", tail: true, zh: "还没有这个平台的账号，去设置添加", en: "No account for this service yet. Add one in Settings." },
  { m: "forge/forbidden", tail: true, zh: "没有权限，令牌权限不够或不是项目成员", en: "Not allowed. The token lacks a scope or you're not a member." },
  { m: "forge/not_found", tail: true, zh: "代码托管平台上找不到这项内容，也可能是你没有查看权限", en: "The hosting service couldn't find it, or you don't have access" },
  { m: "forge/rate_limited", tail: true, zh: "请求太频繁，稍后再试", en: "Too many requests. Try again later." },
  { m: "forge/tls", tail: true, zh: "这台主机的 HTTPS 证书不受信任（自签或私有 CA）。把证书加入系统信任列表后再试", en: "This host's HTTPS certificate isn't trusted (self-signed or private CA). Add it to your system's trusted certificates and try again" },
  { m: "forge/network", tail: true, zh: "连不上托管平台，检查网络或代理", en: "Can't reach the hosting service. Check the network or proxy." },
  { m: "forge/too_many_redirects", exact: true, zh: "跳转太多次，没有完成请求", en: "Too many redirects" },
  { m: "forge/host_not_allowed", exact: true, zh: "这个地址与账号所在的主机不一致，为安全起见没有发送令牌", en: "This address doesn't match the account's host, so Meowo didn't send the token" },
  { m: "forge/token_rejected", exact: true, zh: "令牌不对或已失效", en: "The token is wrong or no longer works" },
  { m: "forge/invalid_token", exact: true, zh: "令牌格式不对", en: "The token doesn't look right" },
  { m: "forge/invalid_user", exact: true, zh: "邮箱格式不对", en: "The email doesn't look right" },
  { m: "forge/invalid_host", exact: true, zh: "主机名不对，写域名即可，如 git.example.com", en: "Enter a host name such as git.example.com" },
  { m: "forge/invalid_platform", exact: true, zh: "不支持这个平台", en: "This service isn't supported" },
  { m: "forge/platform_mismatch", tail: true, zh: "这台主机运行的不是所选的平台，请换一个平台再试", en: "This host runs a different service. Choose another platform and try again" },
  { m: "forge/gitee_com_only", exact: true, zh: "只支持 gitee.com，Gitee 企业版与私有部署暂不支持", en: "Only gitee.com is supported. Gitee Enterprise and self-hosted Gitee aren't." },
  { m: "forge/bitbucket_cloud_only", exact: true, zh: "只支持 Bitbucket Cloud（bitbucket.org）", en: "Only Bitbucket Cloud (bitbucket.org) is supported" },
  // ── GitHub 连接（github.rs：设备码登录、凭据库）──
  { m: "github/network", tail: true, zh: "连不上 GitHub，检查网络或代理", en: "Can't reach GitHub. Check the network or proxy." },
  { m: "github/login_failed", tail: true, zh: "GitHub 登录失败", en: "GitHub sign-in failed" },
  { m: "github/unauthorized", exact: true, zh: "GitHub 不接受这个登录", en: "GitHub rejected this sign-in" },
  { m: "github/credential_unsupported", exact: true, zh: "这个系统不支持保存 GitHub 登录", en: "This system can't store the GitHub sign-in" },
  { m: "github/credential_failed", tail: true, zh: "读写系统凭据库失败", en: "Couldn't access the system credential store" },
  { m: "github/failed", tail: true, zh: "GitHub 请求失败", en: "GitHub request failed" },
  { m: "remote/bind_failed", tail: true, zh: "无法监听这个端口", en: "Couldn't listen on this port" },
  // ── 设置落盘（settings.rs save_settings_unlocked）──
  // T-2（2026-11-12）：写盘失败此前是系统原话（「拒绝访问。 (os error 5)」），没主语也没下一步。
  // ── 每家 Agent 的自定义命令 / 启动参数 / 环境变量（agent_launch.rs）──
  { m: "agent_launch/command_missing", tail: true, zh: "找不到设置里填的程序", en: "Can't find the program set for this agent" },
  { m: "agent_launch/unclosed_quote", exact: true, zh: "启动参数里有没闭合的引号", en: "The launch arguments have an unclosed quote" },
  { m: "agent_launch/env_name_invalid", exact: true, zh: "变量名只能用字母、数字和下划线，不能以数字开头", en: "Use letters, digits and underscores only, not starting with a digit" },
  { m: "agent_launch/env_value_empty", exact: true, zh: "值不能是空的", en: "The value can't be empty" },
  { m: "agent_launch/env_reserved", tail: true, zh: "这个变量由 Meowo 自己设置，不能改", en: "Meowo sets this variable itself" },
  { m: "settings/write_failed", tail: true, zh: "配置文件可能是只读的，或正被别的程序占用", en: "The settings file may be read-only or in use by another program" },
  // ── 诊断日志（diaglog.rs）──
  { m: "diag/bad_extension", exact: true, zh: "只能导出成 .txt 或 .log 文件", en: "Export only to .txt or .log files" },
  { m: "diag/no_log", exact: true, zh: "还没有诊断日志", en: "No diagnostic log yet." },
  { m: "diag/write_failed", tail: true, zh: "日志没能导出", en: "Couldn't export the log" },
  // ── 导出会话（fsutil.rs export_text_file）──
  { m: "export/bad_extension", exact: true, zh: "只能导出成 .md 或 .txt 文件", en: "Export only to .md or .txt files" },
  { m: "export/write_failed", tail: true, zh: "文件没能写入", en: "Couldn't write the file" },
  // ── 用编辑器打开目录（editors.rs）──
  { m: "editor/dir_missing", exact: true, zh: "项目目录不存在", en: "Project directory not found" },
  { m: "editor/not_found", exact: true, zh: "没找到这个编辑器，可能已卸载", en: "Editor not found; it may have been uninstalled" },
  // 对话窗右侧面板（browser_pane.rs / shell_terminal.rs）。
  { m: "browser_pane/blocked_url", exact: true, zh: "面板浏览器只能打开 http/https 网页", en: "The panel browser only opens http/https pages" },
  { m: "browser_pane/bad_url", exact: true, zh: "网址格式不对", en: "That doesn't look like a valid address" },
  { m: "browser_pane/too_many", exact: true, zh: "浏览器页签开太多了（最多 16 个），先关掉一些", en: "Too many browser tabs (16 max). Close some first." },
  { m: "browser_pane/download_missing", exact: true, zh: "文件已经不在了，可能被移动或删除", en: "The file is gone. It may have been moved or deleted." },
  { m: "browser_pane/agent_active", exact: true, zh: "Agent 正在操作，先点「接管」再手动控制浏览器", en: "The agent is in control. Select Take over before using the browser." },
  { m: "browser_pane/not_found", exact: true, zh: "这个浏览器页签已经关掉了", en: "This browser tab has been closed" },
  { m: "browser_ext/not_supported", exact: true, zh: "当前系统暂不支持面板浏览器扩展。", en: "Panel browser extensions aren't supported on this OS." },
  { m: "browser_ext/bad_dir", exact: true, zh: "这个目录里没有 manifest.json，请选择扩展的解压根目录。", en: "No manifest.json found. Choose the unpacked extension root folder." },
  { m: "browser_ext/bad_manifest", exact: true, zh: "manifest.json 格式无效或版本不受支持，请选择其他扩展目录。", en: "Invalid or unsupported manifest.json. Choose another extension folder." },
  { m: "browser_ext/not_found", exact: true, zh: "没找到这个扩展，可能已被浏览器更新或移除，请点「刷新」。", en: "Extension not found. It may have been updated or removed. Select Refresh." },
  { m: "browser_ext/disabled", exact: true, zh: "面板浏览器扩展尚未开启，请先打开总开关。", en: "Panel browser extensions are turned off. Enable the switch first." },
  { m: "browser_ext/not_enabled", exact: true, zh: "这个扩展还没有启用，请先打开它的开关。", en: "This extension isn't enabled yet. Turn it on first." },
  { m: "browser_ext/not_loaded", exact: true, zh: "还没拿到扩展编号，请先新开一个浏览器页签完成加载。", en: "Extension ID isn't ready yet. Open a new browser tab to load it first." },
  { m: "browser_ext/no_page", exact: true, zh: "这个扩展没有可打开的设置页或弹窗页。", en: "This extension doesn't provide a settings or popup page." },
  { m: "browser_ext/no_chat_window", exact: true, zh: "请先打开一个对话窗口，再打开扩展设置页。", en: "Open a chat window first, then open the extension settings page." },
  { m: "browser_ext/load_failed", exact: true, zh: "扩展没能加载，请检查目录是否完整后重试。", en: "Couldn't load the extension. Check the folder and try again." },
  { m: "shell_terminal/not_found", exact: true, zh: "这个终端已经关掉了", en: "This terminal has been closed" },
  { m: "shell_terminal/exited", exact: true, zh: "这个终端里的程序已经退出了", en: "The program in this terminal has exited" },
  { m: "editor/spawn_failed", tail: true, zh: "编辑器没能打开", en: "Couldn't open the editor" },
  // ── 会话标记（session_command.rs apply_archived）：目录已删的会话不放回进行中 ──
  { m: "session/dir_missing", exact: true, zh: "这个会话的目录已经删掉了，无法继续。它会留在「已完成」里，你仍然可以查看记录", en: "This session's folder has been deleted, so it can't continue. It stays in Done, where you can still read its history." },
  // ── 在原项目里继续（origin_continue.rs）：目录已删的会话搬到原项目主目录续接 ──
  { m: "relocate/unsupported", exact: true, zh: "这个 Agent 无法在原项目里接着这段对话。可以在原项目新开会话", en: "This agent can't continue this conversation in the original project. Start a new session there instead." },
  { m: "relocate/origin_missing", exact: true, zh: "原项目也不在了，无法继续。你仍然可以查看记录", en: "The original project is gone too, so this session can't continue. You can still read its history." },
  { m: "relocate/not_missing", exact: true, zh: "这个会话的目录还在，直接恢复即可", en: "This session's folder still exists. Resume it as usual." },
  { m: "relocate/still_running", exact: true, zh: "这个会话还在运行，等它结束后再继续", en: "This session is still running. Wait for it to finish, then continue." },
  { m: "relocate/record_missing", exact: true, zh: "找不到这段对话的记录，无法接着聊。可以在原项目新开会话", en: "This conversation's history wasn't found, so it can't continue. Start a new session in the original project instead." },
  { m: "relocate/copy_failed", exact: true, zh: "没能把对话记录带到原项目，会话保持原样。可以重试，或在原项目新开会话", en: "Couldn't bring the conversation into the original project, so nothing changed. Try again, or start a new session there." },
  { m: "relocate/record_path", exact: true, zh: "没能把对话记录带到原项目，会话保持原样。可以重试，或在原项目新开会话", en: "Couldn't bring the conversation into the original project, so nothing changed. Try again, or start a new session there." },
  // ── 虚拟工作区（workspace.rs）：带路径的几条按前缀匹配，把出问题的那个文件夹接在后面 ──
  { m: "workspace/name_empty", exact: true, zh: "请给工作区起个名字", en: "Give the workspace a name" },
  { m: "workspace/name_too_long", exact: true, zh: "名字太长了，请控制在 60 个字以内", en: "The name is too long. Keep it under 60 characters." },
  { m: "workspace/no_dirs", exact: true, zh: "请至少添加一个文件夹", en: "Add at least one folder" },
  { m: "workspace/name_taken", exact: true, zh: "已有同名的工作区（从列表中移除的也算），换个名字", en: "A workspace with this name already exists (including removed ones)" },
  { m: "workspace/not_found", exact: true, zh: "找不到这个工作区，可能已被移除。请关掉后重新打开", en: "This workspace wasn't found. It may have been removed. Close this and open it again." },
  { m: "workspace/dir_missing:", tail: true, zh: "这个文件夹不存在：", en: "This folder doesn't exist: " },
  { m: "workspace/dir_too_broad:", tail: true, zh: "不能添加整个磁盘或用户主目录，请选具体的项目文件夹：", en: "You can't add a whole drive or your home folder. Choose a project folder instead: " },
  { m: "workspace/dir_inside_meowo:", tail: true, zh: "不能添加 Meowo 的数据目录，或包含它的文件夹：", en: "You can't add Meowo's data folder or a folder that contains it: " },
  { m: "rules/conflict", zh: "规则已更改或正在保存。请复制草稿，再重新载入。", en: "Rules changed or are being saved. Copy your draft before reloading." },
  { m: "rules/invalid", zh: "请修正 rules.json 的格式，再重新载入。", en: "Fix the format of rules.json and reload." },
  { m: "memory/capture", zh: "有记忆未能保存。", en: "A memory could not be saved." },
  { m: "workspace/instructions_changed", zh: "工作区说明文件有改动或无法核对，已暂停更新。请先检查说明文件和公共规则。", en: "Workspace instructions changed or could not be verified. Check the files and shared rules before updating." },
  { m: "memory/read", zh: "暂时无法读取公共记忆。", en: "Couldn’t load shared memories." },
  { m: "memory/changed", zh: "部分记忆已更新或存在冲突，本次批量操作已取消。", en: "A memory changed or conflicts with another. The batch was canceled." },
  { m: "memory/write", zh: "无法更新公共记忆，请重试。", en: "Couldn’t update shared memories. Try again." },
  { m: "rules/read", zh: "无法读取 rules.json，请检查读取权限。", en: "Check read permissions for rules.json." },
  { m: "rules/write", zh: "无法保存规则，请检查写入权限。", en: "Couldn’t save rules. Check write permissions." },
  { m: "workspace/write_failed:", tail: true, zh: "没能保存工作区：", en: "Couldn't save the workspace: " },
  // ── 已合并 worktree 的清理（worktree.rs）。判定原因码前端另有展示文案，这里兜删除时的失败 ──
  { m: "worktree/busy", exact: true, zh: "目录还被占用（可能有终端停在里面），什么都没删", en: "The folder is still in use (maybe a terminal is open in it). Nothing was deleted." },
  { m: "worktree/no_cwd", exact: true, zh: "这个会话没有记录工作目录", en: "This session has no working folder on record" },
  { m: "worktree/not_repo", exact: true, zh: "这个目录不在 git 仓库里", en: "This folder isn't in a git repository" },
  { m: "worktree/not_worktree", exact: true, zh: "这是仓库主目录，不是 worktree", en: "This is the main checkout, not a worktree" },
  { m: "worktree/dir_missing", exact: true, zh: "目录已经不在了", en: "The folder is already gone" },
  { m: "worktree/gh_unavailable", exact: true, zh: "没有这个平台的账号或令牌已失效，判断不了 PR 有没有合并", en: "No account for this service, or its token stopped working, so the PR status is unknown" },
  { m: "worktree/no_pr", exact: true, zh: "这个分支没有 PR", en: "This branch has no PR" },
  { m: "worktree/not_merged_local", exact: true, zh: "查不到 PR 的状态，本地记录显示这个分支还没合并到主分支", en: "Couldn't check the PR, and the local branch hasn't been merged into the main branch yet" },
  { m: "worktree/pr_open", exact: true, zh: "PR 还没合并", en: "The PR isn't merged yet" },
  { m: "worktree/pr_closed", exact: true, zh: "PR 已关闭，没有合并", en: "The PR was closed without merging" },
  { m: "worktree/dirty", exact: true, zh: "还有文件改动没提交", en: "There are uncommitted changes" },
  { m: "worktree/untracked", exact: true, zh: "还有新文件没提交", en: "There are new files not committed" },
  { m: "worktree/nested_repo", exact: true, zh: "目录里还有别的仓库或 worktree", en: "There are other repos or worktrees inside this folder" },
  { m: "worktree/hidden_changes", exact: true, zh: "有文件被设置为忽略改动，无法确认它们是否改过", en: "Some files are set to ignore changes, so Meowo can't tell whether they changed" },
  { m: "worktree/unpushed", exact: true, zh: "有提交还没推到远端", en: "Some commits haven't been pushed" },
  { m: "worktree/submodule_dirty", exact: true, zh: "子模块里有改动", en: "A submodule has changes" },
  { m: "worktree/submodule_unpushed", exact: true, zh: "子模块里有提交还没推", en: "A submodule has commits that haven't been pushed" },
  { m: "worktree/shared_session", exact: true, zh: "还有进行中的会话在用这个目录", en: "An open session is using this folder" },
  { m: "worktree/detached", exact: true, zh: "当前不在任何分支上", en: "Not on a branch" },
  { m: "worktree/locked", exact: true, zh: "这个 worktree 被锁定了", en: "This worktree is locked" },
  { m: "worktree/target_changed", exact: true, zh: "目录和确认时看到的不一样了，没有删除，请重新检查", en: "The folder no longer matches what you confirmed. Nothing was deleted; check again." },
  { m: "worktree/partial_removed", tail: true, zh: "删到一半失败：目录里部分文件已经删掉，本地分支保留", en: "Deletion failed partway: some files in the folder were deleted; the local branch was kept" },
  { m: "worktree/still_exists", exact: true, zh: "文件已删，空目录被占用没能删掉", en: "Files removed, but the empty folder is in use and was left behind" },
  { m: "worktree/unlink_failed", tail: true, zh: "没能移除目录里的链接，目录保持原样", en: "Couldn't remove the links inside the folder. The folder was left as is" },
  { m: "worktree/remove_failed", tail: true, zh: "没能删除目录。目录里的链接已移除，它们指向的原文件没有受影响", en: "Couldn't delete the folder. Links inside it were removed, and the files they point to are untouched" },
  { m: "worktree/git_failed", tail: true, zh: "git 没能运行", en: "Couldn't run git" },
  // 做空第二轮 R10（2026-11-12）：原句只说了现名，没说删除停在哪一步。改名试探在动任何文件之前（worktree.rs
  // rename_probe），所以如实说「没删任何文件」，用户知道文件都在、只是换了名字。
  { m: "worktree/probe_restore", tail: true, zh: "没有删除任何文件。目录被临时改名后没能改回，现在的名字以 .meowo-probe 加数字结尾", en: "Nothing was deleted. The folder was renamed for a lock check and couldn't be renamed back. Its name now ends in .meowo-probe and a number" },
  // ── 手机推送（push.rs）──
  { m: "push/invalid_url", exact: true, zh: "推送地址无效，请从 Bark App 里复制", en: "Invalid push URL; copy it from the Bark app" },
  { m: "push/missing_key", exact: true, zh: "推送地址缺少设备密钥，请从 Bark App 里重新复制完整地址", en: "The push URL is missing the device key. Copy the full URL from the Bark app again" },
  { m: "push/http_", tail: true, zh: "推送服务器拒绝了请求", en: "The push server rejected the request" },
  { m: "push/send_failed", tail: true, zh: "推送没发出去，检查网络或代理", en: "Push failed; check the network or proxy" },
  // ── 会话 / 终端 ──
  { m: "无效 session_id", exact: true, zh: "会话已失效，请重新打开", en: "Session is no longer valid; reopen it" },
  { m: "会话不存在", exact: true, zh: "会话不存在", en: "Session not found" },
  { m: "目录不存在", exact: true, zh: "项目目录不存在", en: "Project directory not found" },
  // 远程新建会话的页内目录浏览(list_subdirectories):手机端可见,英文界面下需双语。
  { m: "目录不存在或不可读", exact: true, zh: "目录不存在或不可读", en: "Folder doesn't exist or isn't readable" },
  { m: "不是目录", exact: true, zh: "这不是一个目录", en: "Not a folder" },
  { m: "目录不可读", exact: true, zh: "目录不可读", en: "Folder isn't readable" },
  { m: "未知 agent", exact: true, zh: "未知的 Agent", en: "Unknown agent" },
  { m: "当前平台不支持", exact: true, zh: "当前平台不支持此操作", en: "Not supported on this platform" },
  { m: "当前平台暂不支持托管终端", exact: true, zh: "当前平台暂不支持托管终端", en: "Managed terminals aren't supported on this platform" },
  { m: "该 Agent 不支持恢复会话", exact: true, zh: "该 Agent 不支持恢复会话", en: "This agent can't resume sessions" },
  { m: "该会话尚未由 Meowo 接管", exact: true, zh: "这个会话没有在 Meowo 里运行，无法在外部终端打开", en: "This session isn't running in Meowo, so it can't be opened in an external terminal" },
  { m: "PTY 会话未运行", exact: true, zh: "会话终端未在运行", en: "The session terminal is not running" },
  { m: "PTY 已结束", exact: true, zh: "会话终端已结束", en: "The session terminal has ended" },
  { m: "PTY 输入通道已关闭", exact: true, zh: "会话终端已结束", en: "The session terminal has ended" },
  { m: "单次 PTY 输入过大", exact: true, zh: "输入内容过大", en: "Input too large" },
  // pty.rs 的 INPUT_BACKLOGGED / RESIZE_BUSY 常量:attach 循环把它们当临时状态跳帧,
  // 但 broker 直返调用方时会落到 UI——不进映射的话英文界面降级出中文原文。
  { m: "Agent 未在读取输入，输入已积压，请稍后重试", exact: true, en: "The agent isn't reading input and it has backed up. Try again in a moment" },
  { m: "PTY 尺寸通道忙（可能已僵死），本次调整跳过", exact: true, zh: "终端暂时没有响应，这次没有调整窗口大小", en: "The terminal isn't responding, so the window size wasn't adjusted" },
  { m: "无法解析 agent 安装形态", exact: true, zh: "无法识别这个 Agent 的安装方式", en: "Couldn't identify how this agent is installed" },
  { m: "未知目标 agent", exact: true, zh: "无法识别要切换到哪个 Agent", en: "Couldn't tell which agent to switch to" },
  { m: "这个 agent 没有对话界面", exact: true, zh: "这个 Agent 没有对话界面", en: "This agent has no chat view" },
  // terminal.rs continue_in_chat：「在对话中继续」的几种拒绝。收终端之前查出来的，终端照旧开着。
  { m: "会话还没启动完，稍后再转成对话", exact: true, en: "The session is still starting. Try continuing in chat in a moment" },
  { m: "这条会话正在转成对话，稍等", exact: true, en: "This session is already switching to chat. Hold on" },
  { m: "项目目录已不存在，无法在原位置恢复会话", exact: true, en: "The project folder no longer exists, so the session can't be resumed there" },
  { m: "终端里的 CLI 没能退出，没有转成对话", exact: true, en: "The CLI in the terminal didn't exit, so the session wasn't switched to chat" },
  { m: "这条会话正在外部终端里运行，先在那边退出再转成对话", exact: true, en: "This session is running in an external terminal. Exit it there first, then continue in chat" },
  // terminal.rs continue_in_terminal：反方向「在终端中继续」。
  { m: "会话还没启动完，稍后再转到终端", exact: true, en: "The session is still starting. Try continuing in the terminal in a moment" },
  { m: "这条会话正在切换，稍等", exact: true, en: "This session is already switching. Hold on" },
  { m: "对话进程没能退出，没有转到终端", exact: true, en: "The chat process didn't exit, so the session wasn't moved to the terminal" },
  { m: "对话已经收掉，但终端没能接上：", tail: true, en: "The chat was closed, but the terminal couldn't pick up the session: " },
  { m: "终端已经收掉，但对话没能接上：", tail: true, en: "The terminal was closed, but chat couldn't pick up the session: " },
  { m: " 没有对话界面", anywhere: true, en: "This agent has no chat view" },
  { m: " 版本太低，用不了对话界面", anywhere: true, en: "This agent's CLI is too old for the chat view. Update it first" },
  { m: "该 agent 未声明登出入口或凭据位置", exact: true, zh: "这个 Agent 不支持在 Meowo 里退出登录", en: "This agent can't be signed out from Meowo" },
  { m: "未知中转 agent：", tail: true, zh: "无法识别中转的 Agent：", en: "Unknown relay agent: " },
  { m: "未知来源 agent", exact: true, zh: "无法识别这个会话来自哪个 Agent", en: "Couldn't tell which agent this session came from" },
  { m: "原会话仍在运行，未重新打开", exact: true, zh: "原会话仍在运行，未重新打开", en: "The original session is still running; nothing was reopened" },
  { m: "无法结束原会话进程", exact: true, zh: "无法结束原会话进程", en: "Couldn't stop the original session process" },
  // terminal.rs restart_session_supported：进程号已过期，什么都没动。侧栏几秒内自己更新进程号，
  // 再点一次即可，不叫人「刷新」（第三轮 #13）。
  { m: "session/pid_changed", exact: true, zh: "会话进程已变，没有结束它，请再试一次", en: "The session process changed, so nothing was stopped. Try again." },
  // tail:后缀有两种——「请先在终端页选择接管」(terminal.rs)与「不能重复接管」(managed_terminal.rs),
  // 都是可执行指引,裁掉就只剩一句干巴巴的现状陈述。
  { m: "会话仍在外部终端运行", tail: true, zh: "会话仍在外部终端运行", en: "The session is still running in an external terminal" },
  // 后端（terminal.rs focus_online_external_viewer）按进程找不到窗口或置前失败。只说发生了什么，
  // 不叫人「手动切换」（做空第二轮 R10）。用户是在 Meowo 终端页点的「在外部终端打开」，这里的终端照常可用。
  { m: "外部终端已在线，但没能带到前台，请手动切换", exact: true, zh: "外部终端已经开着，但没能切到它的窗口", en: "The external terminal is already open, but Meowo couldn't switch to its window" },
  { m: "打开外部同步终端失败", zh: "打开外部终端失败", en: "Couldn't open the external terminal" },
  { m: "打开外部终端失败", zh: "无法打开外部终端", en: "Couldn't open the external terminal" },
  { m: "同步会话失败", tail: true, zh: "同步会话失败", en: "Couldn't sync the session" },
  // tail 透传:后端秒退探测的报错带输出尾部(「…（退出码 N）：tail」),zh 必须原样保留;
  // 英文界面下该消息本就是英文,不会命中此中文前缀。
  { m: "Agent 启动后立即退出", tail: true, zh: "Agent 启动后立即退出", en: "The agent exited right after starting" },
  { m: "该会话所属账号", zh: "会话所属账号已被删除，无法恢复", en: "This session's account was deleted; it can't be resumed" },
  { m: "请选择工作目录", exact: true, zh: "请选择工作目录", en: "Pick a working directory" },
  { m: "无法定位当前账号目录", exact: true, zh: "找不到当前账号的数据目录", en: "Couldn't locate the current account directory" },
  // 后端是锁中毒（lib.rs / pty.rs LOCK_POISONED：别的线程持锁时崩了）。「重开 Meowo 可恢复」仍是叫人重启
  // （做空第二轮 R10，2026-11-12）。Meowo 里没有能修好它的按钮，如实说发生了什么、这次操作没执行。
  { m: "内部状态异常", zh: "后台任务出错中断，这次操作没有执行", en: "A background task crashed, so this action didn't run" },
  // ── 审批 ──
  { m: "审批请求已结束", exact: true, zh: "审批请求已结束", en: "The approval request has ended" },
  { m: "审批请求不属于该会话", exact: true, zh: "该审批属于另一条会话", en: "This approval belongs to another session" },
  { m: "无效的审批选项", exact: true, zh: "该审批选项已失效", en: "That approval option is no longer valid" },
  { m: "审批选项已失效", exact: true, zh: "该审批选项已失效", en: "That approval option is no longer valid" },
  { m: "runtime_request/not_resumable", exact: true, zh: "该提问已结束，不能再通过此卡片回答", en: "This question has ended and can no longer be answered from this card" },
  { m: "runtime_request/already_resolved", exact: true, zh: "该提问已用另一份答案回答", en: "This question has already been answered differently" },
  { m: "runtime_request/session_mismatch", exact: true, zh: "该提问属于另一条会话", en: "This question belongs to another session" },
  { m: "runtime_request/unsupported", exact: true, zh: "这个请求不能在这里回答，请在终端里作答", en: "This request can't be answered here. Answer it in the terminal" },
  // ── 后台会话(bgpty / managed_terminal)──
  { m: "该后台会话未接入", exact: true, zh: "后台会话未连接", en: "Background session not attached" },
  { m: "后台会话已结束或被 Agent 收回", exact: true, zh: "后台会话已经结束", en: "The background session has ended" },
  { m: "后台会话不接受终端按键", zh: "后台会话不接受终端按键，请在对话页发消息", en: "Background sessions ignore terminal keys; send from the chat page" },
  { m: "找不到 Agent 的控制通道", zh: "暂时连不上后台会话，请稍后重试", en: "Couldn't reach the background session. Try again shortly" },
  { m: "连接后台会话", tail: true, zh: "无法连接后台会话", en: "Couldn't connect to the background session" },
  { m: "写后台会话", tail: true, zh: "消息没能送进后台会话，请重试", en: "Couldn't deliver to the background session; try again" },
  { m: "向后台会话发送失败", tail: true, zh: "消息没能送进后台会话，请重试", en: "Couldn't deliver to the background session; try again" },
  { m: "等待后台会话回执失败", tail: true, zh: "后台会话未确认收到消息", en: "The background session didn't acknowledge the message" },
  { m: "后台会话未确认收到消息", zh: "后台会话未确认收到消息，请稍后重试", en: "The background session didn't acknowledge the message; try again" },
  { m: "后台会话拒绝了这条消息", tail: true, zh: "后台会话拒绝了这条消息", en: "The background session rejected this message" },
  { m: "消息为空", exact: true, zh: "消息为空", en: "Empty message" },
  // ── 切换引擎(handoff)──
  { m: "该 Agent 不提供结构化会话记录，无法携带上下文切换", exact: true, zh: "Meowo 无法读取这个 Agent 的会话记录，不能带着上下文切换", en: "Meowo can't read this agent's conversation history, so it can't switch with context" },
  { m: "会话记录为空，没有可交接的上下文", exact: true, zh: "会话记录为空，没有可交接的内容", en: "The transcript is empty; nothing to hand off" },
  { m: "未找到会话记录文件", exact: true, zh: "找不到会话记录文件", en: "Transcript file not found" },
  { m: "找不到会话记录文件", exact: true, zh: "找不到会话记录文件", en: "Transcript file not found" },
  { m: "会话缺少工作目录", zh: "会话缺少工作目录，无法在原目录启动", en: "The session has no working directory; can't start it in place" },
  { m: "写入交接文件失败", tail: true, zh: "没能保存要带到新会话的上下文", en: "Couldn't save the context for the new session" },
  // ── 对话记录 ──
  { m: "该 Agent 不提供结构化会话记录", exact: true, zh: "Meowo 无法读取这个 Agent 的会话记录", en: "Meowo can't read this agent's conversation history" },
  { m: "找不到该子任务的记录", exact: true, zh: "找不到该子任务的记录", en: "No record found for this subtask" },
  // ── 账号 / 登录 / 安装 ──
  { m: "没有这个账号", exact: true, zh: "账号不存在", en: "Account not found" },
  { m: "账号名不能为空", exact: true, zh: "账号名不能为空", en: "Account name can't be empty" },
  { m: "该 agent 不支持多账号", exact: true, zh: "该 Agent 不支持多账号", en: "This agent doesn't support multiple accounts" },
  { m: "该 agent 不支持 API 中转", exact: true, zh: "该 Agent 不支持 API 中转", en: "This agent doesn't support API relay" },
  { m: "该 agent 不支持 API Key 登录", exact: true, zh: "该 Agent 不支持 API Key 登录", en: "This agent doesn't support API-key sign-in" },
  { m: "该 agent 未声明登录入口", exact: true, zh: "该 Agent 没有登录入口", en: "This agent has no sign-in method" },
  { m: "登录操作已结束或已被替换", exact: true, zh: "本次登录已结束或被新的登录替换", en: "The sign-in attempt has ended or was replaced" },
  { m: "启动终端失败：无法拉起登录流程", exact: true, zh: "无法打开终端进行登录", en: "Couldn't open a terminal to start sign-in" },
  { m: "启动终端失败：无法拉起安装命令", exact: true, zh: "无法打开终端进行安装", en: "Couldn't open a terminal to run the installer" },
  { m: "解析不到该账号的目录", zh: "找不到该账号的数据目录", en: "Couldn't locate this account's data directory" },
  { m: "找不到该账号的数据目录", exact: true, zh: "找不到该账号的数据目录", en: "Couldn't locate this account's data directory" },
  { m: "找不到默认账号的数据目录", exact: true, zh: "找不到默认账号的数据目录", en: "Couldn't locate the default account's data directory" },
  { m: "解析不到该 agent 的安装实况", zh: "无法确认该 Agent 的安装状态", en: "Couldn't determine this agent's install state" },
  // ── 多账号结构化 reason 码(profile/mod.rs 的 coded(),S-9)──
  // 前后端约定:错误串 = `profile/<code>: <detail>`,tail 把 detail(路径/错误原文)透传保留排障信息。
  // 长前缀在前:delete-dir-failed-unrestored 会被 delete-dir-failed 抢先命中。
  { m: "profile/delete-dir-failed-unrestored", tail: true, zh: "账号已从列表移除，目录没能删掉", en: "Removed from the list, but its folder couldn't be deleted" },
  { m: "profile/archive-failed", tail: true, zh: "没能移到归档文件夹，可能有程序占用。关掉后重试", en: "Couldn't move them to the archive folder. Something may be using them. Close it and retry" },
  { m: "profile/delete-dir-failed", tail: true, zh: "账号目录没能删掉，入口已恢复。关掉占用它的程序后重试", en: "Couldn't delete the account folder, so the entry was restored. Close whatever is using it and retry" },
  { m: "profile/has-live-sessions", tail: true, zh: "该账号还有进行中的会话，请先结束这些会话再合并；进行中会话数", en: "End this account's live sessions before merging; live sessions" },
  { m: "profile/api-write-failed", tail: true, zh: "没能保存账号配置，请重试", en: "Couldn't save the account settings. Try again" },
  { m: "relay/secret-required", zh: "请填写 API Key", en: "Enter an API key" },
  { m: "relay/model-required", zh: "请填写模型", en: "Enter a model" },
  { m: "relay/api-profile-unsupported", tail: true, zh: "这个 Agent 不支持 API 账号", en: "This agent doesn't support API accounts" },
  { m: "profile/create-dir-failed", tail: true, zh: "创建账号目录失败", en: "Couldn't create the account folder" },
  { m: "profile/read-dir-failed", tail: true, zh: "读取账号目录失败", en: "Couldn't read the account folder" },
  { m: "profile/copy-failed", tail: true, zh: "复制账号数据失败", en: "Couldn't copy account data" },
  { m: "profile/read-file-failed", tail: true, zh: "读取账号数据失败", en: "Couldn't read account data" },
  { m: "profile/write-file-failed", tail: true, zh: "写入账号数据失败", en: "Couldn't write account data" },
  { m: "该 agent 没有可用的一键安装命令", exact: true, zh: "该 Agent 不支持一键安装", en: "One-click install isn't available for this agent" },
  { m: "未找到该 agent 的可执行目录", exact: true, zh: "找不到该 Agent 的安装目录", en: "Couldn't find this agent's install directory" },
  { m: "下载失败", tail: true, zh: "下载失败", en: "Download failed" },
  { m: "下载安装脚本失败", tail: true, zh: "下载安装脚本失败", en: "Couldn't download the install script" },
  { m: "执行安装失败", tail: true, zh: "安装失败", en: "Installation failed" },
  { m: "启动安装失败", tail: true, zh: "无法启动安装", en: "Couldn't start the installation" },
  { m: "安装程序以退出码", zh: "安装程序执行失败", en: "The installer exited with an error" },
  // ── API 中转(relay.rs)──
  // 后端常把 agent id 拼在句首(「claude 的中转地址…」「claude 插件不支持…」),
  // 前缀够不着,这批用 anywhere;zh 一律缺省(原文即中文,保留句首的 agent id)。
  { m: "未知中转 agent", tail: true, zh: "未知的中转 Agent", en: "Unknown relay agent" },
  { m: "插件不支持 API 中转", anywhere: true, en: "This agent's plugin doesn't support API relay" },
  { m: "当前安装版本不支持 API 中转", exact: true, zh: "当前安装版本不支持 API 中转", en: "The installed version doesn't support API relay" },
  { m: "中转地址必须以 http:// 或 https:// 开头", anywhere: true, en: "Relay URL must start with http:// or https://" },
  { m: "中转地址格式无效", anywhere: true, en: "Invalid relay URL" },
  { m: "中转地址缺少主机名", anywhere: true, en: "Relay URL is missing a host" },
  // validate_http_url 的明文守卫:被「{id} 的{e}」包在句中,anywhere 够中;整句作 m,无 tail 可带。
  { m: "http:// 明文地址仅允许本机回环（127.0.0.1、::1、localhost），远程中转请改用 https://", anywhere: true, en: "Plain http:// relay URLs are loopback-only (127.0.0.1, ::1, localhost); use https:// for remote relays" },
  { m: "中转地址与已保存的中转配置不一致", anywhere: true, zh: "中转地址与已保存的配置不一致，请先保存中转地址", en: "Relay URL doesn't match the saved relay config; save the relay URL first" },
  { m: "中转模型不能为空", anywhere: true, en: "Relay model can't be empty" },
  // 覆盖「请先保存中转密钥」与「请先保存 {id} 的中转密钥」两种形态。
  { m: "中转密钥", anywhere: true, en: "Save the relay key first" },
  { m: "安装形态", anywhere: true, en: "Couldn't determine the agent's install type" },
  { m: "中转返回的模型列表不是有效 JSON", exact: true, zh: "中转返回的模型列表不是有效 JSON", en: "The relay returned invalid JSON for the model list" },
  { m: "中转返回的模型列表格式不受支持", exact: true, zh: "中转返回的模型列表格式不受支持", en: "Unsupported model-list format from the relay" },
  { m: "中转没有返回可用模型", exact: true, zh: "中转没有返回可用模型", en: "The relay returned no models" },
  // 这两条会被「查询模型失败：{e}」包一层,anywhere+tail 把内层译出来、参数照带;
  // 必须排在「查询模型失败」前缀项之前。
  { m: "中转返回 HTTP", anywhere: true, tail: true, en: "The relay returned HTTP" },
  { m: "连接中转失败", anywhere: true, tail: true, en: "Couldn't reach the relay" },
  { m: "查询模型失败", tail: true, zh: "查询模型失败", en: "Couldn't fetch models" },
  // ── 代理 ──
  { m: "已选「自定义代理」，但代理地址为空", exact: true, zh: "已选自定义代理，请填写代理地址", en: "Custom proxy selected. Enter a proxy address" },
  { m: "代理地址为空", exact: true, zh: "代理地址为空", en: "Proxy address is empty" },
  { m: "代理地址不能含空格", exact: true, zh: "代理地址不能含空格", en: "Proxy address can't contain spaces" },
  // tail 带上「{scheme}」与可用协议列表,排障信息不丢(同「代理端口无效」的处理)。
  { m: "不支持的代理协议", tail: true, zh: "不支持的代理协议", en: "Unsupported proxy protocol" },
  { m: "代理地址缺少主机", exact: true, zh: "代理地址缺少主机", en: "Proxy address is missing a host" },
  { m: "代理端口无效", tail: true, zh: "代理端口无效", en: "Invalid proxy port" },
  { m: "代理地址无效", tail: true, zh: "代理地址无效", en: "Invalid proxy address" },
  { m: "host:port:user:pass 四段都不能为空", zh: "host:port:user:pass 四段都不能为空", en: "All four host:port:user:pass parts are required" },
  // ── 更新 ──
  { m: "请先检查更新", exact: true, zh: "请先检查更新", en: "Check for updates first" },
  { m: "更新尚未下载完成", exact: true, zh: "更新还没下载完", en: "The update hasn't finished downloading" },
  // 下载 60 秒没有新数据，被看门狗中止（lib.rs stall_watchdog）。下一轮检查会重新下载。
  { m: "update/stalled", exact: true, zh: "下载没有进展，已停止", en: "The download stalled and was stopped" },
  // ── 文件 / git / 打开方式 ──
  { m: "附件过大", zh: "附件过大（上限 32 MB）", en: "Attachment too large (max 32MB)" },
  { m: "空附件", exact: true, zh: "附件是空的", en: "Empty attachment" },
  { m: "不是文件", exact: true, zh: "所选路径不是文件", en: "The selected path is not a file" },
  { m: "不是目录", exact: true, zh: "所选路径不是目录", en: "The selected path is not a directory" },
  { m: "路径不存在", exact: true, zh: "路径不存在", en: "Path not found" },
  { m: "路径超出工作目录", exact: true, zh: "路径超出工作目录", en: "Path is outside the working directory" },
  { m: "无法读取文件", tail: true, zh: "无法读取文件", en: "Couldn't read the file" },
  { m: "无法读取目录", tail: true, zh: "无法读取目录", en: "Couldn't read the directory" },
  { m: "不是支持的图片格式", exact: true, zh: "不支持的图片格式", en: "Unsupported image format" },
  { m: "git status 执行失败", zh: "git status 执行失败", en: "git status failed" },
  { m: "files/invalid_name", exact: true, zh: "名称无效，换一个名称再试", en: "Choose a valid file or folder name" },
  { m: "files/protected", exact: true, zh: "无法修改这个路径，检查文件权限和链接目标", en: "This path is protected. Check permissions and links" },
  { m: "files/exists", exact: true, zh: "已有同名文件或文件夹", en: "A file or folder with that name already exists" },
  { m: "files/missing", exact: true, zh: "文件或文件夹已移走", en: "The file or folder has moved" },
  { m: "files/not_editable", exact: true, zh: "这个文件含有二进制内容或无法作为文本编辑", en: "This file contains binary data or cannot be edited as text" },
  { m: "files/encoding", exact: true, zh: "当前编码无法保存这些字符，原文件已保留", en: "The original encoding cannot represent this text. The file is unchanged" },
  { m: "files/changed", exact: true, zh: "文件已在外部修改，未覆盖。复制草稿后重新打开并刷新文件", en: "The file changed elsewhere. Copy your draft and refresh the file before editing again" },
  { m: "files/write_failed", tail: true, zh: "无法写入文件", en: "Could not write the file" },
  { m: "git/history_failed", exact: true, zh: "无法读取提交记录，检查仓库和文件是否已提交", en: "Could not read history. Check the repository and whether the file has been committed" },
  { m: "git/history_large", exact: true, zh: "这次提交或文件太大，无法完整显示", en: "This commit or file is too large to display" },
  { m: "git/branch_dirty", exact: true, zh: "有未提交的改动或未跟踪的文件，先处理这些文件再试", en: "Commit your changes and handle untracked files before continuing" },
  { m: "git/branch_invalid", exact: true, zh: "分支名称无效", en: "Invalid branch name" },
  { m: "git/branch_occupied", exact: true, zh: "这个分支正在其他工作树中使用", en: "This branch is in use by another worktree" },
  { m: "git/branch_changed", exact: true, zh: "分支已变化，刷新分支列表后再试", en: "Branches have changed. Refresh the list and try again" },
  { m: "git/branch_unmerged", exact: true, zh: "这个分支还没有合并到当前分支，无法删除", en: "This branch has not been merged into the current branch" },
  { m: "git/not_fast_forward", exact: true, zh: "分支已分叉，无法快进。先合并或变基再试", en: "Branches diverged. Merge or rebase first" },
  { m: "git/no_upstream", exact: true, zh: "当前分支还没有设置上游分支", en: "The current branch has no upstream" },
  { m: "git/diff_failed", exact: true, zh: "暂时无法读取文件差异", en: "Could not load the diff" },
  { m: "未检测到该编辑器", exact: true, zh: "未检测到该编辑器", en: "Editor not found" },
  { m: "不允许的链接", exact: true, zh: "不允许打开该链接", en: "This link isn't allowed" },
  { m: "无效链接", exact: true, zh: "链接无效", en: "Invalid link" },
  { m: "只支持 http/https 链接", exact: true, zh: "只支持 http/https 链接", en: "Only http/https links can be opened" },
  { m: "该文件类型没有关联应用", exact: true, zh: "该文件类型没有关联应用", en: "No app is associated with this file type" },
  { m: "该打开方式已不可用", exact: true, zh: "该打开方式已不可用", en: "That app is no longer available" },
  { m: "terminal/process_not_exclusive", exact: true, zh: "这个会话可能和别的会话共用同一个程序，为了不误关其他会话，Meowo 没有结束它。请在原终端里退出这个会话后再试", en: "This session may share a program with other sessions, so Meowo didn't stop it to avoid closing them too. Exit the session in its original terminal, then try again" },
  // 终端输入框里有草稿 / 认不出输入框不再走这张表：对话页自己收草稿，收不掉时错误条按结局给文案与出路
  // （见 views/chat/nativeDraft 的 ComposerBlocked，文案在 zh.ts 的 composer* 几条）。
  { m: "terminal/composer_partial", exact: true, zh: "上一条消息可能还留在终端输入框里，所以没有再写一遍。你的消息原文已保留", en: "The previous message may still be in the terminal input box, so it wasn't entered again. Your message is kept" },
  // ── Lead 工作流（reporter lead 模块的结构化 reason）──
  { m: "lead/claude_missing", exact: true, zh: "没找到 Claude Code 的配置目录，请先安装并登录 Claude Code", en: "Claude Code's config folder wasn't found. Install and sign in to Claude Code first" },
  { m: "lead/reporter_missing", exact: true, zh: "找不到 meowo-reporter，请重新安装 Meowo", en: "meowo-reporter is missing. Reinstall Meowo" },
  { m: "lead/user_file_exists", exact: true, zh: "该账号已有你自己的同名 Lead 技能或审查角色，已停止安装以保留原文件", en: "This account already has your own Lead skill or reviewer role. Installation stopped to preserve your files" },
  // 团队（team.rs）：用户文件和插件冲突的错误后面带着路径，按前缀匹配、把路径接在译文后。
  { m: "team/user_file_exists", tail: true, zh: "已有你自己的同名团队文件，没有覆盖，已停止安装", en: "You already have your own team file with the same name. It was left untouched and installation stopped" },
  { m: "team/plugin_conflict", tail: true, zh: "检测到另一份 team 插件，先从 CLAUDE_CODE_PLUGIN_DIRS 去掉它", en: "Another team plugin is loaded. Remove it from CLAUDE_CODE_PLUGIN_DIRS first" },
  { m: "team/config_changed", exact: true, zh: "配置文件刚被别处改过，已重新载入，请再改一次", en: "The config file was just changed elsewhere. It has been reloaded, so please make your change again" },
  { m: "team/config_broken", exact: true, zh: "配置文件格式有误，请先修正，再回到这里修改", en: "The config file is malformed. Fix it, then come back here to make changes" },
  { m: "team/config_unreadable", tail: true, zh: "读不出配置文件", en: "Could not read the config file" },
  { m: "team/taste_missing", exact: true, zh: "找不到品味清单文件", en: "The taste list file was not found" },
  { m: "team/lead_required", exact: true, zh: "团队要和 Lead 工作流一起用，请先打开 Lead 工作流", en: "The team works on top of the Lead workflow. Turn on the Lead workflow first" },
  { m: "lead/settings_invalid", exact: true, zh: "CLI 配置格式不正确，未修改该配置", en: "The CLI configuration is malformed and was left unchanged" },
  { m: "lead/provider_missing", exact: true, zh: "未找到该 CLI，请先安装并完成设置", en: "This CLI was not found. Install it and complete its setup first" },
  { m: "lead/provider_unsupported", exact: true, zh: "该 CLI 暂不支持安装 Lead 工作流", en: "Lead installation is not supported for this CLI yet" },
  { m: "lead/version_unsupported", exact: true, zh: "尚未验证此 CLI 版本的 Lead 接入，未修改配置", en: "Lead support has not been verified for this CLI version. Its configuration was left unchanged" },
  { m: "lead/variant_unsupported", exact: true, zh: "该 CLI 变体暂不支持 Lead 接入", en: "Lead is not supported for this CLI variant yet" },
  { m: "lead/profile_missing", exact: true, zh: "该账号配置已不存在，请重新选择账号", en: "This account configuration no longer exists. Choose another account and retry" },
  // 设置页 Lead 行的自动继续副作用说明（插件声明 LeadCap::continue_notes）；leader 在关卡 Q 接受了这条风险，要求写明。
  { m: "lead/reviewer_disabled", exact: true, zh: "Codex 的配置里关闭了子任务，Lead 审查需要它，请先开启后重试", en: "Subagents are turned off in your Codex configuration. Lead review needs them, so turn them on first" },
  { m: "lead/config_changed", exact: true, zh: "CLI 配置在安装期间发生变化，请重试", en: "The CLI configuration changed during installation. Please retry" },
  { m: "lead/read_failed", exact: true, zh: "无法读取 Lead 配置，请检查目录权限后重试", en: "Could not read the Lead configuration. Check folder permissions and retry" },
  { m: "lead/write_failed", exact: true, zh: "无法保存 Lead 配置，请检查目录权限后重试", en: "Could not save the Lead configuration. Check folder permissions and retry" },
  { m: "lead/backup_failed", exact: true, zh: "无法备份 CLI 原配置，已停止安装", en: "Could not back up the original CLI configuration. Installation stopped" },
  { m: "lead/rollback_incomplete", exact: true, zh: "安装失败且部分配置未能还原，请检查备份后再重试", en: "Installation failed and some configuration could not be restored. Check the backup before retrying" },
  { m: "lead/reporter_path_invalid", exact: true, zh: "Lead 运行程序路径无效，请重新安装 Meowo", en: "The Lead runtime path is invalid. Reinstall Meowo" },
  { m: "lead/asset_path_invalid", exact: true, zh: "Lead 安装文件路径无效，请重新安装 Meowo", en: "A Lead installation file path is invalid. Reinstall Meowo" },
  { m: "lead/native_hooks_unsupported", exact: true, zh: "这个 CLI 暂不支持 Lead 工作流", en: "This CLI doesn't support the Lead workflow yet" },
  { m: "lead/worker_failed", exact: true, zh: "Lead 设置未能完成，请重试", en: "Lead setup could not be completed. Please retry" },
  { m: "lead/gate_missing", exact: true, zh: "关卡已经不在了", en: "This gate no longer exists" },
  { m: "lead/snapshot_stale", exact: true, zh: "暂时无法更新 Lead 进度，连接恢复后自动刷新", en: "Couldn't update Lead progress. It will refresh once the connection is back" },
  { m: "lead/gate_unreadable", exact: true, zh: "无法读取关卡文件，请检查文件访问权限", en: "The gate file could not be read. Check file access permissions" },
  { m: "lead/publication_unreadable", exact: true, zh: "读不到已发布的关卡，请让 Agent 重新发布", en: "Couldn't read the published gate. Ask the agent to publish it again" },
  { m: "lead/file_too_large", exact: true, zh: "任务文件超过读取上限，请让 Agent 精简内嵌内容并保留证据文件引用", en: "A task file exceeds the read limit. Ask the agent to reduce embedded content while keeping evidence file references" },
  { m: "lead/publication_invalid", exact: true, zh: "关卡记录有误，已停止处理。请让 Agent 检查任务记录", en: "The gate record is inconsistent, so processing stopped. Ask the agent to check the task records" },
  { m: "lead/publication_history_missing", exact: true, zh: "关卡历史归档缺失，不能重新执行旧请求，请核对任务备份", en: "A gate history archive is missing. The old request cannot be replayed; check the task backup" },
  { m: "lead/publication_too_large", exact: true, zh: "关卡记录超过容量限制，未完成本次操作。请让 Agent 检查任务记录大小", en: "The gate records exceed the size limit. This operation was not completed. Ask the agent to check the task record size" },
  { m: "lead/publication_write_failed", exact: true, zh: "关卡记录未能保存，请检查文件访问权限和磁盘空间后重试", en: "The gate record could not be saved. Check file permissions and disk space, then retry" },
  { m: "lead/waiter_required", exact: true, zh: "这个 Kimi 会话还没准备好接收本关卡的答复，请让 Agent 先启动等待后再发布", en: "This Kimi session isn't ready to wait for this gate's answer yet. Ask the agent to start waiting, then publish" },
  { m: "lead/publication_busy", exact: true, zh: "关卡正在处理另一项操作，请稍后重试", en: "Another gate operation is in progress. Retry shortly" },
  { m: "lead/gate_unpublished", exact: true, zh: "这张验收卡 Agent 还没正式发出，稍等几秒会出现正式的卡片", en: "The agent hasn't issued this review card yet. The issued card will appear in a few seconds" },
  { m: "lead/answer_too_large", exact: true, zh: "答复超过容量限制，未保存，请缩短意见后重试", en: "The answer exceeds the size limit and was not saved. Shorten the note and retry" },
  { m: "lead/gate_id_reused", exact: true, zh: "这个关卡编号已经使用过，请让 Agent 用新编号重新发布", en: "This gate ID has already been used. Ask the agent to publish with a new ID" },
  { m: "lead/decision_unconsumed", exact: true, zh: "Agent 还没有处理你的上一条回答，请让 Agent 先处理它", en: "The agent hasn't handled your previous answer yet. Ask it to handle that first" },
  { m: "lead/command_invalid", exact: true, zh: "Lead 命令参数不正确，请让 Agent 核对任务路径、关卡编号和版本", en: "The Lead command arguments are invalid. Ask the agent to check the task path, gate ID and version" },
  { m: "lead/task_missing", exact: true, zh: "找不到 Lead 任务目录，请核对任务位置", en: "The Lead task directory was not found. Check its location" },
  { m: "lead/gate_invalid", exact: true, zh: "关卡文件格式不对", en: "The gate file is malformed" },
  { m: "lead/receipt_invalid", exact: true, zh: "验收记录有误，这次验收没有完成，原来的任务记录都还在。请让 Agent 重新发起验收", en: "The review record is invalid, so this review wasn't completed. Your task records are unchanged. Ask the agent to issue a new review" },
  { m: "lead/review_reload", exact: true, zh: "当前版本的 Meowo 无法确认这次验收，请更新 Meowo 后再试", en: "This version of Meowo can't confirm this review. Update Meowo and try again" },
  { m: "lead/review_reissue", exact: true, zh: "这是旧版的验收卡，无法完成验收。请让 Agent 重新发起验收", en: "This is an older review card and can't be completed. Ask the agent to issue a new review" },
  { m: "lead/review_changed", exact: true, zh: "验收范围已经变化，请让 Agent 按当前清单重新发起验收", en: "The review scope has changed. Ask the agent to issue a new review for the current checklist" },
  { m: "lead/acceptance_invalid", exact: true, zh: "验收清单格式有误，无法签署。请让 Agent 修复后重新发起验收", en: "The checklist is malformed and cannot be signed. Ask the agent to repair it and issue a new review" },
  { m: "lead/gate_changed", exact: true, zh: "关卡已经更新，请看最新的卡片", en: "The gate has changed. Check the latest card" },
  // 卡片会在报这个错时自己重读关卡（LeadGateCard 的 STALE_GATE），不叫人去找对话窗里没有的「刷新」（走查 C-11）。
  { m: "lead/gate_bad_choice", exact: true, zh: "选项不属于当前关卡，已重新读取，请重选", en: "That option isn't part of this gate. It was reloaded, so pick again" },
  { m: "lead/gate_closed", exact: true, zh: "这个关卡已经回答过了", en: "This gate has already been answered" },
  { m: "lead/gate_too_many_questions", exact: true, zh: "一张卡最多 5 道题，请让 Agent 拆成几张卡", en: "A card can hold at most 5 questions. Ask the agent to split it" },
  { m: "lead/gate_too_many_options", exact: true, zh: "一道题最多 8 个选项，请让 Agent 精简选项", en: "A question can have at most 8 options. Ask the agent to trim them" },
  { m: "lead/gate_questions_kind", exact: true, zh: "只有决定卡和提问卡能分多道题", en: "Only decision and question cards can have several questions" },
  { m: "lead/gate_question_invalid", exact: true, zh: "关卡里的题目格式不对，请让 Agent 检查后重发", en: "A question on this card is malformed. Ask the agent to fix it and reissue" },
  { m: "lead/outputs_invalid", exact: true, zh: "成果清单格式不对，没能显示，其余内容不受影响", en: "The outputs list is malformed and wasn't shown. Everything else is unaffected" },
  { m: "lead/review_parent_interrupt:", tail: true, zh: "主会话中断了本轮独立审查，报告路径为 ", en: "The parent session stopped the review for " },
  { m: "lead/review_interrupted:", tail: true, zh: "独立审查中断，报告路径为 ", en: "The review was interrupted for " },
  { m: "lead/review_failed:", tail: true, zh: "独立审查运行失败，报告路径为 ", en: "The review failed to run for " },
  { m: "lead/review_result_invalid:", tail: true, zh: "无法核实审查结果，报告路径为 ", en: "Could not verify the review result for " },
  { m: "lead/review_report_missing:", tail: true, zh: "独立审查报告缺失，未收到 ", en: "The independent review report is missing: " },
  { m: "lead/review_report_incomplete:", tail: true, zh: "独立审查报告未写完，缺少总结论：", en: "The independent review report is incomplete, with no final conclusion: " },
  { m: "lead/review_report_unreadable:", tail: true, zh: "独立审查报告无法读取：", en: "The independent review report could not be read: " },
  { m: "lead/status_conflict", exact: true, zh: "任务标成了完成，但还有没处理的关卡或没通过的验收项", en: "The task is marked done, but a gate is still open or a check hasn't passed" },
  // ── 窗口 ──
  { m: "创建对话窗口失败", tail: true, zh: "打开对话窗口失败", en: "Couldn't open the chat window" },
  { m: "打开对话窗口失败", tail: true, zh: "打开对话窗口失败", en: "Couldn't open the chat window" },
  { m: "切换会话失败", tail: true, zh: "切换会话失败", en: "Couldn't switch session" },
];

/** 是否含汉字(CJK 统一表意文字基本区,后端 sentinel 均落在此区间)。 */
const hasHan = (text: string): boolean => /[一-鿿]/.test(text);

/**
 * 反查:一句已经格式化好的用户文案对应哪个后端错误码(`模块/代码`)。给运行日志用——日志只记代码,
 * 不记可能带路径或正文的原文。只认结构化的错误码,老的中文原文前缀不算。认不出返回 null。
 */
export function backendErrorCode(message: string, locale: string): string | null {
  const isZh = locale.startsWith("zh");
  for (const entry of ENTRIES) {
    if (!/^[a-z_]+\/[a-z0-9_]+$/.test(entry.m)) continue;
    const base = isZh ? entry.zh : entry.en;
    if (base === undefined ? message.startsWith(entry.m) : message === base || (entry.tail && message.startsWith(base))) return entry.m;
  }
  return null;
}

/**
 * 把后端错误(通常是 `invoke` reject 出来的 String)格式化成当前语言的用户文案。
 * @param raw    任意错误值(Error / string / unknown),内部先转字符串。
 * @param locale 当前界面 locale(取 `t.locale`),zh 开头视为中文界面。
 */
export function formatBackendError(raw: unknown, locale: string): string {
  const text = raw instanceof Error ? raw.message : String(raw ?? "");
  const isZh = locale.startsWith("zh");
  for (const entry of ENTRIES) {
    const idx = entry.anywhere
      ? text.indexOf(entry.m)
      : entry.exact
        ? (text === entry.m ? 0 : -1)
        : (text.startsWith(entry.m) ? 0 : -1);
    if (idx < 0) continue;
    // zh 缺省:原文本就是中文,整句照放(不做 tail 拼接,保留句首前缀)。
    const base = isZh ? entry.zh : entry.en;
    if (base === undefined) return text;
    // tail:把「：具体原因」原样带上——译文负责可读,原因负责排障。
    return entry.tail && !entry.exact ? base + text.slice(idx + entry.m.length) : base;
  }
  // 未命中:中文界面原样显示(原文本就是中文);英文界面遇到中文原文时降级为通用前缀,
  // 保留原文便于反馈排查——比一句纯中文可读。
  if (!isZh && hasHan(text)) return `Operation failed: ${text}`;
  return text;
}
