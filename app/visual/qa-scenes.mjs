// 补看场景：现有矩阵拍不到、要靠真实操作才出现的状态（弹层、悬停、键盘焦点），
// 以及缩放 150%、620 最小宽 + 右侧面板、2560 超宽这些状态维度。只拍 dpr 2。
// 字段：name 文件名前缀；scene / params 交给 harness 页（?scene=…&<params>）；size [宽, 高]；
// steps 见 shoot.mjs 的 runSteps；sel 截图前必须在的元素；langs / themes 省略时是中文、深浅各一张。
const TA = ".chat-compose textarea";
const W620 = [620, 760];
const PHONE = [375, 812];
const SETTINGS = [620, 460];
// 已结束回合的过程块默认收起：点开才看得到里面的工具行。回合栏（消息自动折叠，默认开）里还套着过程块，
// 点开外层才挂出里层（挂载要等一拍），所以点两遍，中间走一下时钟；每遍只点当时收着的。
const OPEN_ONCE = ["eval", "document.querySelectorAll('.turn-fold:not(.is-open) > .turn-fold-head').forEach((b) => b.click())"];
const OPEN_FOLDS = [OPEN_ONCE, ["tick", 50], OPEN_ONCE, ["tick", 50]];
// 窗口失焦、期间轮询带回新消息、再回到前台（新消息分隔线，chat/newRows.tsx）。
const AWAY = [
  ["eval", "document.hasFocus = () => false; window.dispatchEvent(new Event('blur')); window.__visualAway = true"],
  ["tick", 4500],
  ["eval", "document.hasFocus = () => true; window.dispatchEvent(new Event('focus'))"],
  ["tick", 300],
];
const MODEL_BTN =".chat-compose .chat-model-select .chat-model-button";
// 设置窗里把「其他平台」那张卡 / 添加表单滚进视口。
const FORGE_SCROLL = "document.querySelector('[data-testid=forge-accounts]')?.scrollIntoView({ block: 'start' })";
const FORGE_ACTIONS_SCROLL = "document.querySelector('[data-testid=forge-device-start]')?.scrollIntoView({ block: 'end' })";
const FORGE_ADD_SCROLL = "document.querySelector('[data-testid=forge-add]')?.scrollIntoView({ block: 'start' })";

/// Lead 面板三个页签一组（数据见 fixtures.ts 的 leadTask("rich")）。open：先点开面板的入口（侧边面板场景不用点）；
/// root：面板所在容器，页签按它找，免得点到另一处的同名页签。验收页展开「已通过与豁免」后悬停第一行（没有证据的那条），
/// checks-open 点开有证据的 M6。
function leadRichShots(prefix, scene, open, root, extra = {}) {
  const pre = open ? [["click", open]] : [];
  const tab = (n) => ["click", `${root} .lead-tab >> nth=${n}`];
  const base = { scene, sel: root, langs: ["zh", "en"], ...extra };
  return [
    { ...base, name: `${prefix}-checks`, steps: [...pre, ["click", `${root} .lead-check-toggle`], ["hover", `${root} .lead-check >> nth=0`]] },
    { ...base, name: `${prefix}-checks-open`, langs: ["zh"], steps: [...pre, ["click", `${root} button.lead-check:has-text("M6")`]] },
    { ...base, name: `${prefix}-decisions`, steps: [...pre, tab(2)] },
    { ...base, name: `${prefix}-progress`, steps: [...pre, tab(3)] },
  ];
}

export const QA_SHOTS = [
  // ── 输入框：斜杠菜单、@ 补全 ──
  { name: "qa-slash", scene: "pop-idle", steps: [["type", TA, "/"]] },
  { name: "qa-slash-620", scene: "pop-idle", size: W620, steps: [["type", TA, "/co"]] },
  { name: "qa-at", scene: "pop-idle", sel: "#chat-at-listbox", steps: [["type", TA, "@"], ["tick", 300]] },
  // ── 侧栏与标题栏的菜单 ──
  { name: "qa-rowmenu", scene: "pop-idle", steps: [["rclick", ".chat-sidebar-item"]] },
  { name: "qa-hover-row", scene: "pop-idle", steps: [["hover", ".chat-sidebar-item >> nth=1"]] },
  { name: "qa-kbd-focus", scene: "pop-idle", steps: [["keys", "Tab", 3]] },
  { name: "qa-tooltip", scene: "pop-idle", steps: [["hover", ".chat-bar button >> nth=0"], ["tick", 900]] },
  // ── 状态维度 ──
  { name: "qa-chat-ui150", scene: "chat", params: "ui=1.5", langs: ["zh", "en"] },
  { name: "qa-chat-ui150-620", scene: "chat", params: "ui=1.5", size: W620 },
  { name: "qa-chat-en-620", scene: "chat", size: W620, langs: ["en"] },
  { name: "qa-panel-en-620", scene: "panel-changes", size: W620, langs: ["en"] },
  { name: "qa-panel-ui150", scene: "panel-changes", params: "ui=1.5" },
  // 面板最大化（占满整张内容面）：内容列封顶居中后，贴内容宽的小控件容易留在面板左缘没跟上
  // （2026-11-12 用户截图：「全部 / 本会话 / 本轮」孤零零贴在最左边）。矩阵里原本没有这个状态。
  { name: "qa-panel-max", scene: "panel-changes", params: "max=1", sel: ".scm-row" },
  { name: "qa-panel-max-2560", scene: "panel-changes", params: "max=1", size: [2560, 1440], sel: ".scm-row" },
  { name: "qa-diff-max-2560", scene: "panel-diff", params: "max=1", size: [2560, 1440], sel: ".chat-diff-code" },
  { name: "qa-files-max-2560", scene: "panel-files", params: "max=1", size: [2560, 1440], sel: ".chat-diff-panel" },
  // Markdown 预览最大化：正文封顶居中，头行（返回 / 文件名 / 预览·源码 / 打开）要跟着同一列走。
  { name: "qa-md-max-2560", scene: "flow-md", params: "max=1", size: [2560, 1440], sel: ".chat-diff-mdview", steps: [["click", ".chat-diff-tree-file:has-text('README.md')"]] },
  { name: "qa-md-max", scene: "flow-md", params: "max=1", sel: ".chat-diff-mdview", steps: [["click", ".chat-diff-tree-file:has-text('README.md')"]] },
  // 「更改」的树状视图、缩放 150% 下的「文件」页签：行高与图标列要跟着缩放和层级走。
  // 会话里另切分支建的 PR：标题栏显示新建的 #171，面板分开列「本会话的 PR」与「当前分支的 PR」。
  { name: "qa-panel-session-pr", scene: "panel-session-pr", sel: "[data-testid=scm-session-prs]" },
  { name: "qa-panel-tree", scene: "panel-changes", sel: ".scm-row.is-dir", steps: [["click", ".scm-tools .chat-diff-layout button >> nth=1"]] },
  { name: "qa-files-ui150", scene: "panel-files", params: "ui=1.5", sel: ".chat-diff-tree-file" },
  // ── 对话流里靠后端状态出现的东西（harness 见 qaFlow.ts）──
  // 子代理发回来的话（<agent-message>）：改前整段当用户气泡摊开（leader 2026-11-12 截图），改后是「子代理消息」块。
  // 它在 flow-states 的中段偏下，滚到它露出来再拍。
  // 离开期间来了新消息：窗口失焦 → 轮询带回几条（fixtures.ts 的 withAwayItems）→ 回到前台，停在「新消息」分隔线上。
  // reasoning：再点开那段 40 行的思考，看展开后限高 320px、框内滚动。
  { name: "qa-new-rows", scene: "chat", sel: ".chat-new-rows", langs: ["zh", "en"], steps: AWAY },
  { name: "qa-reasoning-cap", scene: "chat", sel: ".chat-reasoning[open]", steps: [...AWAY, ...OPEN_FOLDS, ["click", ".chat-reasoning[data-enter-id='away-r1'] > summary"], ["eval", "document.querySelector('.chat-reasoning[open]').scrollIntoView({ block: 'center' })"]] },
  { name: "qa-agent-msg", scene: "flow-states", sel: ".chat-crossmsg", langs: ["zh", "en"], steps: [["eval", "(() => { const t0 = performance.now(); const id = setInterval(() => { const el = [...document.querySelectorAll('.chat-crossmsg')].pop(); el && el.scrollIntoView({ block: 'center' }); if (performance.now() - t0 > 1200) clearInterval(id); }, 100); })()"], ["tick", 1500]] },
  // Lead hook 与用户正文同条落盘：正文仍是气泡，hook 收成下面的系统记录（实拍 IMG_2252）。
  { name: "qa-mixed-user", scene: "flow-mixed-user", size: W620, sel: ".chat-user-bubble" },
  { name: "qa-lead", scene: "flow-lead", sel: ".lead-gate-card", langs: ["zh", "en"], steps: [["click", ".dock-workbar .ui-pill"]] },
  { name: "qa-lead-open", scene: "flow-lead", sel: ".lead-gate-card", steps: [["click", ".dock-workbar .ui-pill"], ["click", ".lead-gate-more"], ["click", ".lead-gate-option >> nth=1"]] },
  { name: "qa-lead-620", scene: "flow-lead", sel: ".lead-gate-card", size: W620, steps: [["click", ".dock-workbar .ui-pill"]] },
  { name: "qa-lead-panel", scene: "flow-lead", sel: ".panel-lead", steps: [["click", ".dock-workbar .ui-pill"]] },
  // 验收关卡：固定选项直接是按钮；点「驳回」展开必填意见框（2026-11-12 Lead 交互优化）。面板里有一条「待实测」。
  { name: "qa-lead-c", scene: "flow-lead-c", sel: ".lead-gate-card", langs: ["zh", "en"], steps: [["click", ".dock-workbar .ui-pill"]] },
  { name: "qa-lead-c-reject", scene: "flow-lead-c", sel: ".lead-gate-card", steps: [["click", ".dock-workbar .ui-pill"], ["click", ".lead-gate-card .is-deny"]] },
  { name: "qa-lead-c-620", scene: "flow-lead-c", sel: ".lead-gate-card", size: W620, steps: [["click", ".dock-workbar .ui-pill"]] },
  { name: "qa-lead-c-panel", scene: "flow-lead-c", sel: ".panel-lead", steps: [["click", ".dock-workbar .ui-pill"]], langs: ["zh", "en"] },
  // Lead 面板三个页签用真实任务目录的内容（2026-11-19 面板打磨）：验收只有有内容的行可展开（悬停第一行：无证据），
  // 决定是一张张卡，进度是倒序时间线。停靠面板与侧边面板各拍一组。
  ...leadRichShots("qa-lead-rich", "flow-lead-rich", ".dock-workbar .ui-pill", ".panel-lead"),
  ...leadRichShots("qa-lead-rich-side", "flow-lead-rich-panel", null, ".side-panel-lead"),
  { name: "qa-queued", scene: "flow-queued", sel: ".chat-queue-row" },
  // 会话状态（2026-11-18）：只剩后台子代理在跑时运行条位置的说明与可发送的输入框；子代理面板的
  // 实时时长与 token（含 SendMessage 续上的那个）；API 卡住等重试时的运行条与侧栏状态点。
  { name: "qa-bg-only", scene: "flow-bg-only", sel: ".chat-running.is-background" },
  { name: "qa-subagents-live", scene: "flow-subagents-live", sel: ".panel-tasks .chat-task-time", steps: [["click", ".dock-workbar .ui-pill >> nth=1"], ["tick", 600]] },
  // 重试行从终端画面里认：先切到终端页让画面落进来，再切回对话页（3 秒内都算新鲜）。
  { name: "qa-api-stalled", scene: "flow-api-stalled", sel: ".chat-running-verb.is-retry", steps: [["tick", 600], ["key", "Control+2"], ["tick", 900], ["key", "Control+1"], ["tick", 300]] },
  { name: "qa-queued-edit", scene: "flow-queued", sel: ".chat-queue-edit", steps: [["hover", ".chat-prompt-queue .chat-queue-row >> nth=0"], ["click", ".chat-prompt-queue .chat-queue-tool[aria-label=\"编辑\"] >> nth=0"]] },
  { name: "qa-queued-paused", scene: "flow-queued-paused", sel: ".chat-queue-head-action" },
  { name: "qa-queued-folded", scene: "flow-queued-paused", sel: ".chat-queue-fold[aria-expanded=\"false\"]", steps: [["click", ".chat-queue-fold"]] },
  { name: "qa-m-queued", page: "mobile", scene: "mobile-queued", size: PHONE, sel: ".chat-queue-row" },
  // 悬停第二条：发送钮、编辑与删除图标一起亮出来。
  { name: "qa-queued-hover", scene: "flow-queued", sel: ".chat-queue-grip", steps: [["hover", ".chat-prompt-queue .chat-queue-row >> nth=1"]] },
  // 键盘排序：第二条的手柄上按上方向键，挪到队首（发送钮跟着换到它左边）。
  { name: "qa-queued-reorder", scene: "flow-queued", sel: ".chat-queue-grip", steps: [["focus", ".chat-prompt-queue .chat-queue-grip >> nth=1"], ["key", "ArrowUp"], ["tick", 600]] },
  { name: "qa-checkpoints", scene: "panel-checkpoints", size: W620, sel: ".checkpoint-panel .chat-diff-tree-file" },
  { name: "qa-checkpoints-confirm", scene: "panel-checkpoints", size: W620, sel: ".chat-modal", steps: [["click", ".checkpoint-actions button >> nth=0"]] },
  { name: "qa-m-checkpoints", page: "mobile", scene: "mobile-checkpoints", size: PHONE, sel: ".checkpoint-panel .chat-diff-tree-file", steps: [["click", ".chat-diff-scope button:last-child"]] },
  { name: "qa-pr-discussion", scene: "panel-pr-review", size: W620, sel: ".pr-comment" },
  { name: "qa-pr-files", scene: "panel-pr-review", size: W620, sel: ".pr-patch", steps: [["click", ".pr-review [role=tab] >> nth=1"]] },
  { name: "qa-pr-monitor", scene: "panel-pr-review", size: W620, sel: ".pr-event", steps: [["click", ".pr-review [role=tab] >> nth=2"]] },
  { name: "qa-pr-confirm", scene: "panel-pr-review", size: W620, sel: ".chat-modal", steps: [["type", ".pr-compose textarea", "这里需要补一个空密码测试。"], ["click", ".pr-compose button >> nth=0"]] },
  { name: "qa-m-pr-review", page: "mobile", scene: "mobile-pr-review", size: PHONE, sel: ".pr-comment", steps: [["click", ".scm-forge-btn[aria-expanded=false]"]] },
  { name: "qa-sync", scene: "flow-sync", sel: ".chat-sync-warn", steps: [["tick", 9000]] },
  { name: "qa-load-error", scene: "flow-error", sel: ".chat-empty.is-error", steps: [["tick", 9000]] },
  { name: "qa-loading", scene: "flow-loading", sel: ".chat-window" },
  { name: "qa-unsupported", scene: "flow-unsupported", sel: ".chat-empty" },
  { name: "qa-earlier", scene: "flow-earlier", sel: ".chat-scroll", steps: [["eval", "document.querySelector('.chat-scroll').scrollTop = 0"]] },
  { name: "qa-handoff", scene: "flow-handoff", sel: ".chat-window", steps: [["eval", "document.querySelector('.chat-scroll').scrollTop = 0"]] },
  { name: "qa-broker", scene: "flow-broker", sel: ".chat-approval-actions", langs: ["zh", "en"] },
  { name: "qa-broker-danger", scene: "flow-broker-danger", sel: ".chat-approval-actions" },
  { name: "qa-broker-reason", scene: "flow-broker", sel: ".chat-approval-reason", steps: [["click", ".chat-approval .is-deny-reason"]] },
  { name: "qa-screen-trust", scene: "flow-screen-trust", sel: ".chat-screen-approval" },
  { name: "qa-screen-command", scene: "flow-screen-command", sel: ".chat-screen-approval" },
  { name: "qa-screen-plan", scene: "flow-screen-plan", sel: ".chat-screen-approval" },
  { name: "qa-screen-question", scene: "flow-screen-question", sel: ".chat-screen-approval" },
  { name: "qa-screen-prompt", scene: "flow-screen-prompt", sel: ".chat-screen-approval" },
  // ── 五家的审批卡、提问卡、提示卡（数据在 cardScenes.ts，样本出处见 src/test/requestSamples.ts）──
  // 五家的审批卡是同一张：换一家只有能力不同的按钮不同（broker 有「说明并拒绝」，屏幕通道有「仅收起」）。
  ...["claude-approval", "codex-approval", "kimi-approval", "antigravity-approval", "opencode-approval", "claude-screen"].flatMap((card) => [
    { name: `qa-card-${card}`, scene: `flow-card-${card}`, size: W620, sel: ".chat-approval-actions" },
    { name: `qa-m-card-${card}`, page: "mobile", scene: `mobile-card-${card}`, size: PHONE, sel: ".chat-approval-actions" },
  ]),
  // 屏幕上认出的提问表单（kimi 方括号、antigravity 编号表单）与提示卡（antigravity 信任页、opencode 的二次确认页）。
  ...["kimi-form", "antigravity-form", "antigravity-trust", "opencode-confirm", "claude-lsp"].flatMap((card) => [
    { name: `qa-card-${card}`, scene: `flow-card-${card}`, size: W620, sel: ".chat-screen-approval" },
    { name: `qa-m-card-${card}`, page: "mobile", scene: `mobile-card-${card}`, size: PHONE, sel: ".chat-screen-approval" },
  ]),
  // 长命令：卡内滚动，输入框不被挤（矮窗与键盘弹出各一张）。
  { name: "qa-card-long-command-short", scene: "flow-card-long-command", size: [620, 480], sel: ".chat-approval-actions" },
  { name: "qa-m-card-long-command-kbd", page: "mobile", scene: "mobile-card-long-command", size: [375, 476], sel: ".chat-approval-actions" },
  // 手机页审批卡「已过期」：假时钟一次拨快 302 秒（jump），倒计时归零。?clock=live 让 Date.now 跟着假时钟走。
  { name: "qa-m-card-expired", page: "mobile", scene: "mobile-card-claude-approval", params: "clock=live", size: PHONE, sel: ".chat-approval-actions", steps: [["jump", 302000]] },
  // ── 四家的工具行与运行状态（harness 见 toolScenes.ts，条目取自四家回放样本；antigravity 的样本待补）──
  // 整份时间线（过程块点开）、运行中、等待审批（工具行写待批准、过程块不收起）、回合出错。手机拍等待审批与整份时间线的底部。
  ...["claude", "codex", "kimi", "opencode"].flatMap((agent) => [
    { name: `qa-tools-${agent}`, scene: `flow-tools-${agent}-all`, size: W620, sel: ".chat-flat-steps .chat-tool", steps: [...OPEN_FOLDS, ["eval", "document.querySelector('.chat-scroll').scrollTop = 0"]] },
    { name: `qa-tools-${agent}-running`, scene: `flow-tools-${agent}-running`, size: W620, sel: '.turn-fold.is-live, .chat-tool[data-state="running"]' },
    // 长回合运行中：过程块收着，组头写进行时的计数和最新调用（2026-12-04 改，原先运行中整段展开）。
    { name: `qa-tools-${agent}-long`, scene: `flow-tools-${agent}-long`, size: W620, sel: ".turn-fold.is-live" },
    { name: `qa-m-tools-${agent}-long`, page: "mobile", scene: `mobile-tools-${agent}-long`, size: PHONE, sel: ".turn-fold.is-live" },
    { name: `qa-tools-${agent}-waiting`, scene: `flow-tools-${agent}-waiting`, size: W620, sel: ".chat-tool-status.is-waiting, .turn-fold.is-running .turn-fold-lead" },
    { name: `qa-tools-${agent}-error`, scene: `flow-tools-${agent}-error`, size: W620, sel: ".chat-message.is-turn-error" },
    { name: `qa-m-tools-${agent}-waiting`, page: "mobile", scene: `mobile-tools-${agent}-waiting`, size: PHONE, sel: ".chat-tool-status.is-waiting, .turn-fold.is-running .turn-fold-lead" },
    { name: `qa-m-tools-${agent}`, page: "mobile", scene: `mobile-tools-${agent}-all`, size: PHONE, sel: ".chat-flat-steps .chat-tool", steps: [...OPEN_FOLDS] },
  ]),
  // 展开一行 diff（codex 的补丁不带行号）、一行失败的命令；待办行（样本里没有，场景里按各家规则补的一条）。
  { name: "qa-tools-codex-diff", scene: "flow-tools-codex-all", size: W620, sel: ".chat-tool[open] .chat-tool-udiff", steps: [...OPEN_FOLDS, ["click", '.chat-tool[data-state="done"]:has(.chat-tool-verb[data-kind="edit"]) > summary']] },
  { name: "qa-m-tools-claude-diff", page: "mobile", scene: "mobile-tools-claude-all", size: PHONE, sel: ".chat-tool[open] .chat-tool-udiff", steps: [...OPEN_FOLDS, ["click", '.chat-tool[data-state="done"]:has(.chat-tool-verb[data-kind="edit"]) > summary']] },
  { name: "qa-tools-claude-fail", scene: "flow-tools-claude-all", size: W620, sel: ".chat-tool.is-error[open]", steps: [...OPEN_FOLDS, ["click", ".chat-tool.is-error > summary"]] },
  { name: "qa-tools-claude-todo", scene: "flow-tools-claude-todo", size: W620, sel: '.chat-tool-icon[data-kind="todo"]', steps: [...OPEN_FOLDS, ["eval", "document.querySelector('.chat-scroll').scrollTop = 0"]] },
  // 运行中又发了一条：命令还在跑，后面跟着回合中途送进去的那句话，那条命令仍是运行中（做空 ③）。
  // opencode 是真实的一场：那句话排在跑完的 ping 之后。
  ...["claude", "codex", "kimi"].flatMap((agent) => [
    { name: `qa-tools-${agent}-midturn`, scene: `flow-tools-${agent}-midturn`, size: W620, sel: '.turn-fold.is-live, .chat-tool[data-state="running"]' },
    { name: `qa-m-tools-${agent}-midturn`, page: "mobile", scene: `mobile-tools-${agent}-midturn`, size: PHONE, sel: '.turn-fold.is-live, .chat-tool[data-state="running"]' },
  ]),
  { name: "qa-tools-opencode-midturn", scene: "flow-tools-opencode-midturn", size: W620, sel: '.turn-fold, .chat-tool[data-state="done"]' },
  { name: "qa-m-tools-opencode-midturn", page: "mobile", scene: "mobile-tools-opencode-midturn", size: PHONE, sel: '.turn-fold, .chat-tool[data-state="done"]' },
  // 子任务块：claude、kimi、codex 同一个组件。codex 的状态取自记录里的开始与结局（在跑、跑完、被叫停）。
  ...["claude", "codex", "kimi"].flatMap((agent) => [
    { name: `qa-tools-${agent}-agents`, scene: `flow-tools-${agent}-agents`, size: W620, sel: "details.chat-subagent", steps: [...OPEN_FOLDS] },
    { name: `qa-m-tools-${agent}-agents`, page: "mobile", scene: `mobile-tools-${agent}-agents`, size: PHONE, sel: "details.chat-subagent", steps: [...OPEN_FOLDS] },
  ]),
  { name: "qa-tools-codex-agents-running", scene: "flow-tools-codex-agents-running", size: W620, sel: ".chat-subagent-status.is-running" },
  { name: "qa-m-tools-codex-agents-running", page: "mobile", scene: "mobile-tools-codex-agents-running", size: PHONE, sel: ".chat-subagent-status.is-running" },
  { name: "qa-image", scene: "flow-image", sel: ".chat-image-thumb-btn" },
  // 手机终端的滚动条：xterm 自绘，平时滚动时才出现、截图场景没有回看。这里强制显示并给滑块一段高度，只为看宽度。
  { name: "qa-m-cli-scroll", page: "mobile", scene: "mobile-cli", size: PHONE, steps: [["tick", 1200], ["eval", "document.querySelectorAll('.chat-remote-xterm .scrollbar.vertical').forEach(e => { e.classList.remove('invisible', 'fade'); e.classList.add('visible'); const s = e.querySelector('.slider'); if (s) { s.style.top = '120px'; s.style.height = '160px'; } })"], ["tick", 200]] },
  // 文件修改卡：长 diff、写入、一次改四个文件（修改/新建/删除/改名）、改失败。展开全部看差异区的高度上限。
  { name: "qa-edits", scene: "flow-images-edits", size: [1100, 900], sel: ".chat-tool", steps: [...OPEN_FOLDS, ["tick", 400]] },
  { name: "qa-edits-open", scene: "flow-images-edits", size: [1100, 1800], sel: ".chat-tool", steps: [...OPEN_FOLDS, ["tick", 400], ["eval", "document.querySelectorAll('details.chat-tool').forEach(d => { d.open = true; })"], ["tick", 400], ["eval", "document.querySelector('.chat-scroll').scrollTop = 0"], ["tick", 200]] },
  { name: "qa-m-edits", page: "mobile", scene: "mobile-images-edits", size: PHONE, sel: ".chat-tool", steps: [...OPEN_FOLDS, ["tick", 600]] },
  { name: "qa-m-edits-open", page: "mobile", scene: "mobile-images-edits", size: [375, 1600], sel: ".chat-tool", steps: [...OPEN_FOLDS, ["tick", 600], ["eval", "document.querySelectorAll('details.chat-tool').forEach(d => { d.open = true; })"], ["tick", 400], ["eval", "document.querySelector('.chat-scroll').scrollTop = 0"], ["tick", 200]] },
  // CLI 会话没在跑：两个按钮同高同宽，主次只靠填色区分。
  { name: "qa-m-cli-ended", page: "mobile", scene: "mobile-cli", params: "ended=1", size: PHONE, sel: ".chat-remote-cli-ended button", steps: [["tick", 800]] },
  { name: "qa-m-attach", page: "mobile", scene: "mobile-images-main", size: PHONE, steps: [["tick", 600], ["eval", "(document.querySelector('.chat-user-bubble.has-attachments')||document.querySelector('.chat-message.is-user')).scrollIntoView({ block: 'center' })"], ["tick", 200]] },
  // 工具回执里的截图：缩略图直接露在工具行下，不用展开。
  { name: "qa-browser-receipt", scene: "flow-browser-receipt", sel: ".chat-tool-media img" },
  // agent 发来的图片（imageScenes.ts）：单张带说明、相册、长图、小图标、正在发送；四种失败、工具行缩略图、正文图片；
  // 悬停露出保存与在文件夹中显示；灯箱带说明与操作。手机同一份数据。
  { name: "qa-images", scene: "flow-images-main", size: [1100, 900], sel: ".chat-sent", steps: [["tick", 400], ["eval", "document.querySelector('.chat-scroll').scrollTop = 0"], ["tick", 300]] },
  // 改前改后对照卡（compare_images）：滑块、红框、差异视图；手机同一份数据。
  { name: "qa-compare", scene: "flow-images-compare", size: [1100, 900], sel: ".chat-compare", steps: [["tick", 600]] },
  { name: "qa-compare-diff", scene: "flow-images-compare", size: [1100, 900], sel: ".chat-compare", steps: [["tick", 600], ["click", ".chat-compare-seg button >> nth=1"], ["tick", 300]] },
  { name: "qa-m-compare", page: "mobile", scene: "mobile-images-compare", size: PHONE, sel: ".chat-compare", steps: [["tick", 600]] },
  // 「点一个」方案卡（offer_choices）：前一张已选（收成一行）、后一张等你选；点选、放大、手机横滑。
  { name: "qa-choices", scene: "flow-images-choices", size: [1100, 1000], sel: ".chat-choices", steps: [["tick", 600]] },
  { name: "qa-choices-picked", scene: "flow-images-choices", size: [1100, 1000], sel: ".chat-choices", steps: [["tick", 600], ["click", ".chat-choice-pick >> nth=1"], ["tick", 200]] },
  { name: "qa-choices-zoom", scene: "flow-images-choices", size: [1100, 800], sel: ".chat-choices", steps: [["tick", 600], ["hover", ".chat-choice >> nth=1"], ["click", ".chat-choice-zoom >> nth=1"], ["tick", 400]] },
  { name: "qa-choices-expanded", scene: "flow-images-choices", size: [1100, 1000], sel: ".chat-choices", steps: [["tick", 600], ["click", ".chat-choices-toggle"], ["tick", 200]] },
  { name: "qa-m-choices", page: "mobile", scene: "mobile-images-choices", size: PHONE, sel: ".chat-choices", steps: [["tick", 600]] },
  // HTML 视图卡（show_html，ViewCard.tsx）：已清理的旧页面、动效对比、可悬停的图表、三个方案都是可交互预览的方案卡。
  { name: "qa-view", scene: "flow-images-view", size: [1100, 1400], langs: ["zh", "en"], steps: [["tick", 1200]] },
  { name: "qa-view-zoom", scene: "flow-images-view", size: [1100, 800], steps: [["tick", 1000], ["eval", "document.querySelectorAll('.chat-view')[1].scrollIntoView({ block: 'center' })"], ["click", ".chat-view >> nth=1 >> .chat-view-btn >> nth=1"], ["tick", 600]] },
  { name: "qa-view-choice-zoom", scene: "flow-images-view", size: [1100, 800], steps: [["tick", 1000], ["eval", "document.querySelector('.chat-choices').scrollIntoView({ block: 'center' })"], ["click", ".chat-choice-zoom >> nth=1"], ["tick", 600]] },
  { name: "qa-m-view", page: "mobile", scene: "mobile-images-view", size: PHONE, langs: ["zh", "en"], steps: [["tick", 1200], ["eval", "document.querySelectorAll('.chat-view')[1].scrollIntoView({ block: 'start' })"], ["tick", 300]] },
  { name: "qa-m-view-zoom", page: "mobile", scene: "mobile-images-view", size: PHONE, steps: [["tick", 1200], ["eval", "document.querySelectorAll('.chat-view')[2].scrollIntoView({ block: 'center' })"], ["click", ".chat-view >> nth=2 >> .chat-view-btn >> nth=1"], ["tick", 500]] },
  { name: "qa-m-view-choices", page: "mobile", scene: "mobile-images-view", size: PHONE, steps: [["tick", 1200], ["eval", "document.querySelector('.chat-choices').scrollIntoView({ block: 'start' })"], ["tick", 400]] },
  { name: "qa-m-view-choice-zoom", page: "mobile", scene: "mobile-images-view", size: PHONE, steps: [["tick", 1200], ["eval", "document.querySelector('.chat-choices').scrollIntoView({ block: 'start' })"], ["click", ".chat-choice-zoom >> nth=0"], ["tick", 500]] },
  // 小表单（ask_form，FormCard.tsx）：前一张已填（收成一行，可展开）、后一张五种字段等你填；漏填必填项提交；手机。
  { name: "qa-form", scene: "flow-images-form", size: [1100, 1100], sel: ".chat-form", langs: ["zh", "en"], steps: [["tick", 600], ["eval", "[...document.querySelectorAll('.chat-form')].pop().scrollIntoView({ block: 'center' })"], ["tick", 200]] },
  { name: "qa-form-missing", scene: "flow-images-form", size: [1100, 1100], sel: ".chat-form", steps: [["tick", 600], ["eval", "[...document.querySelectorAll('.chat-form')].pop().scrollIntoView({ block: 'center' })"], ["click", ".chat-form-option >> nth=1"], ["click", "button.chat-choices-send"], ["tick", 200]] },
  { name: "qa-form-filled", scene: "flow-images-form", size: [1100, 900], sel: ".chat-form", steps: [["tick", 600], ["eval", "document.querySelector('.chat-scroll').scrollTop = 0"], ["click", ".chat-form.is-settled .chat-choices-toggle"], ["tick", 200]] },
  { name: "qa-form-other", scene: "flow-images-form", size: [1100, 1100], sel: ".chat-form", steps: [["tick", 600], ["eval", "[...document.querySelectorAll('.chat-form')].pop().scrollIntoView({ block: 'center' })"], ["click", ".chat-form-option >> nth=3"], ["type", ".chat-form-field >> nth=1 >> input", "内测群"], ["tick", 200]] },
  { name: "qa-m-form", page: "mobile", scene: "mobile-images-form", size: PHONE, sel: ".chat-form", langs: ["zh", "en"], steps: [["tick", 600], ["eval", "[...document.querySelectorAll('.chat-form')].pop().scrollIntoView({ block: 'start' })"], ["tick", 200]] },
  // 手机预览：点正文里的 localhost 链接与行内代码里的接口地址；后者没在监听，原因就地跟在后面。
  { name: "qa-m-preview", page: "mobile", scene: "mobile-images-preview", size: PHONE, sel: ".chat-message.is-assistant", langs: ["zh", "en"], steps: [["tick", 600], ["eval", "window.open = () => null"], ["click", ".chat-message.is-assistant code.chat-md-link-code"], ["tick", 400]] },
  // 手机键盘弹起（375×476 模拟可视高度）时点表单里的输入框：表单要占满可视区，不被顶栏和输入框挤成一条缝。
  { name: "qa-m-form-kbd", page: "mobile", scene: "mobile-images-form", size: [375, 476], steps: [["tick", 600], ["eval", "[...document.querySelectorAll('.chat-form')].pop().scrollIntoView({ block: 'start' })"], ["tick", 200], ["click", ".chat-form input >> nth=0"], ["tick", 400]] },
  { name: "qa-m-form-kbd-long", page: "mobile", scene: "mobile-images-form", size: [375, 476], steps: [["tick", 600], ["eval", "[...document.querySelectorAll('.chat-form')].pop().scrollIntoView({ block: 'start' })"], ["tick", 200], ["click", ".chat-form textarea >> nth=-1"], ["tick", 400]] },
  // AI 交文件 + 主动提醒（FileCard.tsx）：桌面看文件卡的三个动作和「已清理」，手机看「下载」。
  { name: "qa-notify", scene: "flow-images-notify", langs: ["zh", "en"], size: [1100, 1080], sel: ".chat-notify-link a" },
  { name: "qa-m-notify", page: "mobile", scene: "mobile-images-notify", langs: ["zh", "en"], size: [375, 1150], sel: ".chat-notify-link a" },
  { name: "qa-deliver", scene: "flow-images-deliver", size: [1100, 900], sel: ".chat-file", steps: [["tick", 600], ["eval", "[...document.querySelectorAll('.chat-file')].pop().scrollIntoView({ block: 'center' })"], ["tick", 200]] },
  { name: "qa-deliver-hover", scene: "flow-images-deliver", size: [1100, 900], sel: ".chat-file", steps: [["tick", 600], ["eval", "[...document.querySelectorAll('.chat-file')].pop().scrollIntoView({ block: 'center' })"], ["tick", 200], ["hover", ".chat-file-btn.is-icon >> nth=-1"], ["tick", 400]] },
  { name: "qa-lift", scene: "flow-images-lift", size: [1100, 1000], sel: ".chat-message.is-assistant", steps: [["tick", 600]] },
  { name: "qa-lift-open", scene: "flow-images-lift", size: [1100, 1400], sel: ".chat-message.is-assistant", steps: [["tick", 600], ...OPEN_FOLDS] },
  { name: "qa-m-lift", page: "mobile", scene: "mobile-images-lift", size: PHONE, sel: ".chat-message.is-assistant", steps: [["tick", 600]] },
  { name: "qa-m-deliver", page: "mobile", scene: "mobile-images-deliver", size: PHONE, sel: ".chat-file", steps: [["tick", 600], ["eval", "[...document.querySelectorAll('.chat-file')].pop().scrollIntoView({ block: 'center' })"], ["tick", 200]] },
  // 选中 AI 回复一段 → 浮出「引用」→ 进输入框；前后各记一次对话区滚动位置，确认没被带走。
  { name: "qa-quote", scene: "flow-images-choices", size: [1100, 900], sel: ".chat-choices", steps: [["tick", 600], ["eval", "document.querySelector('.chat-scroll').scrollTop = 0"], ["tick", 200], ["eval", "(() => { const p = document.querySelector('.chat-message.is-assistant .chat-text p'); const n = p.firstChild; const r = document.createRange(); r.setStart(n, 2); r.setEnd(n, Math.min(14, n.textContent.length)); const s = getSelection(); s.removeAllRanges(); s.addRange(r); document.dispatchEvent(new Event('selectionchange')); })()"], ["tick", 200]] },
  { name: "qa-m-quote", page: "mobile", scene: "mobile-images-choices", size: PHONE, sel: ".chat-choices", steps: [["tick", 600], ["eval", "document.querySelector('.chat-scroll').scrollTop = 0"], ["tick", 200], ["eval", "(() => { const p = document.querySelector('.chat-message.is-assistant .chat-text p'); const n = p.firstChild; const r = document.createRange(); r.setStart(n, 2); r.setEnd(n, Math.min(14, n.textContent.length)); const s = getSelection(); s.removeAllRanges(); s.addRange(r); document.dispatchEvent(new Event('selectionchange')); })()"], ["tick", 200]] },
  { name: "qa-quote-inserted", scene: "flow-images-choices", size: [1100, 900], sel: ".chat-choices", steps: [["tick", 600], ["eval", "document.querySelector('.chat-scroll').scrollTop = 0"], ["tick", 200], ["eval", "(() => { const p = document.querySelector('.chat-message.is-assistant .chat-text p'); const n = p.firstChild; const r = document.createRange(); r.setStart(n, 2); r.setEnd(n, Math.min(14, n.textContent.length)); const s = getSelection(); s.removeAllRanges(); s.addRange(r); document.dispatchEvent(new Event('selectionchange')); })()"], ["tick", 200], ["log", "document.querySelector('.chat-scroll').scrollTop"], ["click", ".chat-quote-button"], ["tick", 300], ["log", "document.querySelector('.chat-scroll').scrollTop"], ["log", "document.querySelector('textarea[aria-label=\"发消息给 Agent\"], .chat-composer textarea')?.value ?? [...document.querySelectorAll('textarea')].map((el) => el.value).join(' | ')"]] },
  // 长回复目录与超长代码块收起：先停在回复开头，再展开目录。
  // 回复末尾的「N 个文件已修改」卡片（imageScenes.ts 的 checks 场景里几轮都改了文件）。
  { name: "qa-turn-changes", scene: "flow-images-checks", size: [1100, 1000], sel: ".chat-turn-changes", steps: [["tick", 600], ["eval", "document.querySelector('.chat-turn-changes').scrollIntoView({ block: 'start' })"], ["tick", 200]] },
  { name: "qa-turn-changes-open", scene: "flow-images-checks", size: [1100, 1000], sel: ".chat-turn-changes", steps: [["tick", 600], ["eval", "document.querySelector('.chat-turn-changes').scrollIntoView({ block: 'start' })"], ["tick", 200], ["click", ".chat-turn-changes-toggle >> nth=0"], ["tick", 300]] },
  { name: "qa-m-turn-changes", page: "mobile", scene: "mobile-images-checks", size: PHONE, sel: ".chat-turn-changes", steps: [["tick", 600], ["eval", "document.querySelector('.chat-turn-changes').scrollIntoView({ block: 'start' })"], ["tick", 200]] },
  { name: "qa-suggest", scene: "flow-images-suggest", size: [1100, 700], sel: ".chat-suggest", steps: [["tick", 3500]] },
  { name: "qa-m-suggest", page: "mobile", scene: "mobile-images-suggest", size: [375, 812], sel: ".chat-suggest", steps: [["tick", 3500]] },
  { name: "qa-outline", scene: "flow-images-outline", size: [1100, 900], sel: ".chat-outline-toggle", steps: [["tick", 600], ["eval", "document.querySelector('.chat-message.is-assistant').scrollIntoView({ block: 'start' })"], ["tick", 200], ["click", ".chat-outline-toggle"], ["tick", 200]] },
  { name: "qa-outline-code", scene: "flow-images-outline", size: [1100, 900], sel: ".chat-md-pre-fold", steps: [["tick", 600], ["eval", "document.querySelector('.chat-md-pre-fold').scrollIntoView({ block: 'center' })"], ["tick", 300], ["log", "(() => { const pre = document.querySelector('.chat-md-pre.is-folded > pre'); return { scrollW: pre.scrollWidth, clientW: pre.clientWidth, scrollH: pre.scrollHeight, clientH: pre.clientHeight }; })()"]] },
  { name: "qa-m-outline", page: "mobile", scene: "mobile-images-outline", size: PHONE, sel: ".chat-outline-toggle", steps: [["tick", 600], ["eval", "document.querySelectorAll('.chat-message.is-assistant h2')[2].scrollIntoView({ block: 'center' })"], ["tick", 200], ["click", ".chat-outline-toggle"], ["tick", 200]] },
  // Claude 提问卡的选项预览：桌面看预览框，手机看加了预览后输入框是否还完整露出。
  { name: "qa-question-preview", scene: "flow-question", size: [1100, 900], sel: ".chat-question-preview" },
  { name: "qa-m-question-preview", page: "mobile", scene: "mobile-question", size: PHONE, sel: ".chat-question-preview", steps: [["tick", 400], ["log", "(() => { const box = document.querySelector('textarea[aria-label]')?.getBoundingClientRect(); return box ? { top: Math.round(box.top), bottom: Math.round(box.bottom), viewport: innerHeight } : 'no-input'; })()"]] },
  { name: "qa-m-choices-picked", page: "mobile", scene: "mobile-images-choices", size: PHONE, sel: ".chat-choices", steps: [["tick", 600], ["click", ".chat-choice-pick >> nth=0"], ["tick", 200]] },
  { name: "qa-images-bottom", scene: "flow-images-main", size: [1100, 900], sel: ".chat-sent", steps: [["tick", 400], ["eval", "document.querySelector('.chat-scroll').scrollTop = 1e6"], ["tick", 300]] },
  { name: "qa-images-states", scene: "flow-images-states", size: [1100, 1000], sel: ".chat-sent-failed", steps: [["tick", 400], ["eval", "document.querySelector('.chat-scroll').scrollTop = 0"], ["tick", 300]] },
  // 过程块展开：截图、读图、写图片三行的动作名都是人话（不露 mcp__meowo__browser_screenshot）。
  // 网络图片的占位：悬停看说明；点了之后同域名放行、进入加载中（演示页里 hero.png 一直不返回）。
  { name: "qa-images-gate-hover", scene: "flow-images-states", size: [1100, 1000], sel: "button.is-gated", steps: [["tick", 400], ["eval", "document.querySelector('button.is-gated').scrollIntoView({ block: 'center' })"], ["tick", 200], ["hover", "button.is-gated"], ["tick", 900]] },
  { name: "qa-images-gate-clicked", scene: "flow-images-states", size: [1100, 1000], sel: ".chat-md-image", steps: [["tick", 400], ["eval", "document.querySelector('button.is-gated').scrollIntoView({ block: 'center' })"], ["tick", 200], ["click", "button.is-gated"], ["tick", 400]] },
  { name: "qa-m-images-gate", page: "mobile", scene: "mobile-images-states", size: PHONE, sel: "button.is-gated", steps: [["tick", 400], ["eval", "document.querySelector('button.is-gated').scrollIntoView({ block: 'center' })"], ["tick", 300]] },
  { name: "qa-images-states-open", scene: "flow-images-states", size: [1100, 1000], sel: ".chat-sent-failed", steps: [["tick", 400], ...OPEN_FOLDS, ["eval", "document.querySelector('.chat-scroll').scrollTop = 0"], ["tick", 300]] },
  { name: "qa-m-images-states-open", page: "mobile", scene: "mobile-images-states", size: PHONE, sel: ".chat-sent-failed", steps: [["tick", 400], ...OPEN_FOLDS, ["eval", "document.querySelector('.chat-scroll').scrollTop = 0"], ["tick", 300]] },
  { name: "qa-images-hover", scene: "flow-images-main", size: [1100, 900], sel: ".chat-sent", steps: [["tick", 400], ["eval", "document.querySelector('.chat-scroll').scrollTop = 0"], ["tick", 300], ["hover", ".chat-sent-tile >> nth=0"]] },
  { name: "qa-images-lightbox", scene: "flow-images-main", size: [1100, 800], sel: ".chat-lightbox", steps: [["tick", 400], ["eval", "document.querySelector('.chat-scroll').scrollTop = 0"], ["tick", 300], ["click", ".chat-sent-open >> nth=0"]] },
  { name: "qa-m-images", page: "mobile", scene: "mobile-images-main", size: PHONE, sel: ".chat-sent", steps: [["tick", 400], ["eval", "document.querySelector('.chat-scroll').scrollTop = 0"], ["tick", 300]] },
  { name: "qa-m-images-bottom", page: "mobile", scene: "mobile-images-main", size: PHONE, sel: ".chat-sent", steps: [["tick", 400], ["eval", "document.querySelector('.chat-scroll').scrollTop = 1e6"], ["tick", 300]] },
  { name: "qa-m-images-states", page: "mobile", scene: "mobile-images-states", size: PHONE, sel: ".chat-sent-failed", steps: [["tick", 400], ["eval", "document.querySelector('.chat-scroll').scrollTop = 1e6"], ["tick", 300]] },
  { name: "qa-m-images-lightbox", page: "mobile", scene: "mobile-images-main", size: PHONE, sel: ".chat-lightbox", steps: [["tick", 400], ["eval", "document.querySelector('.chat-scroll').scrollTop = 0"], ["tick", 300], ["click", ".chat-sent-open >> nth=0"]] },
  // 四家真机发图样本（后端真实解析的条目，imageScenes.ts 的 real-<家>；antigravity 的待补）：桌面深浅、手机浅色各一张，外加灯箱打开态。
  ...["claude", "codex", "kimi", "opencode"].flatMap((agent) => [
    { name: `qa-images-real-${agent}`, scene: `flow-images-real-${agent}`, size: [1100, 760], sel: ".chat-sent img", steps: [["tick", 400], ...OPEN_FOLDS, ["tick", 300]] },
    { name: `qa-m-images-real-${agent}`, page: "mobile", scene: `mobile-images-real-${agent}`, size: PHONE, themes: ["light"], sel: ".chat-sent img", steps: [["tick", 400], ...OPEN_FOLDS, ["tick", 300]] },
  ]),
  { name: "qa-images-real-lightbox", scene: "flow-images-real-opencode", size: [1100, 760], sel: ".chat-lightbox", steps: [["tick", 400], ["click", ".chat-sent-open >> nth=0"], ["tick", 300]] },
  { name: "qa-m-images-real-lightbox", page: "mobile", scene: "mobile-images-real-opencode", size: PHONE, themes: ["light"], sel: ".chat-lightbox", steps: [["tick", 400], ["click", ".chat-sent-open >> nth=0"], ["tick", 300]] },
  { name: "qa-lightbox", scene: "flow-image", sel: ".chat-lightbox", steps: [["click", ".chat-image-thumb-btn"]] },
  { name: "qa-drop", scene: "flow-drop", sel: ".chat-drop-overlay" },
  { name: "qa-search", scene: "flow-states", sel: ".chat-search-host", steps: [["key", "Control+f"], ["type", ".chat-search-input", "schema"]] },
  { name: "qa-msgnav", scene: "flow-states", sel: ".chat-msg-nav", steps: [["hover", ".chat-msg-nav [data-nav-id] >> nth=0", { force: true }]] },
  { name: "qa-mode-menu", scene: "pop-idle", steps: [["click", ".chat-compose .chat-mode-button"]] },
  { name: "qa-model-menu", scene: "pop-idle", sel: ".chat-model-quick", steps: [["click", MODEL_BTN]] },
  { name: "qa-model-picker", scene: "pop-idle", sel: ".chat-model-picker", steps: [["click", MODEL_BTN], ["click", ".chat-model-quick-more"]], langs: ["zh", "en"] },
  { name: "qa-at-search", scene: "pop-idle", sel: "#chat-at-listbox", steps: [["type", TA, "@log"], ["tick", 400]] },
  { name: "qa-annotate", scene: "flow-annotate", sel: ".chat-annotator", steps: [["click", ".chat-attachment-annotate"], ["tick", 600]] },
  { name: "qa-attachment", scene: "flow-annotate", sel: ".chat-attachment.is-image" },
  // ── 标题栏 ──
  { name: "qa-title-menu", scene: "pop-idle", sel: ".chat-title-actions", steps: [["click", ".chat-title-btn"]], langs: ["zh", "en"] },
  { name: "qa-title-overflow", scene: "panel-changes", size: W620, sel: ".chat-title-actions", steps: [["click", ".chat-title-btn"]] },
  { name: "qa-open-menu", scene: "pop-idle", sel: ".tb-open-menu", steps: [["click", ".tb-open-chev"]] },
  { name: "qa-rename", scene: "pop-idle", sel: ".chat-modal .ns-input", steps: [["click", ".chat-title-btn"], ["click", ".chat-title-actions .dd-item:has-text('重命名')"]] },
  { name: "qa-rename-error", scene: "flow-rename-error", sel: ".chat-modal-error", steps: [["click", ".chat-title-btn"], ["click", ".chat-title-actions .dd-item:has-text('重命名')"], ["type", ".chat-modal .ns-input", " v2"], ["key", "Enter"]] },
  { name: "qa-context-tip", scene: "pop-idle", sel: ".tip", steps: [["hover", ".chat-context"], ["tick", 500]] },
  // ── 侧栏 ──
  { name: "qa-side-batch", scene: "pop-idle", sel: ".chat-sidebar-batch", steps: [["click", ".chat-sidebar-item >> nth=0", { modifiers: ["Control"] }], ["click", ".chat-sidebar-item >> nth=1", { modifiers: ["Control"] }]], langs: ["zh", "en"] },
  { name: "qa-side-rename", scene: "pop-idle", sel: ".chat-sidebar-edit", steps: [["rclick", ".chat-sidebar-item >> nth=1"], ["click", ".ctx-menu .ctx-item:has-text('重命名')"]] },
  { name: "qa-side-search", scene: "pop-idle", sel: ".chat-sidebar-deep-hit", steps: [["type", ".chat-sidebar-search input", "schema"], ["tick", 500], ["click", ".chat-sidebar-deep .chat-sidebar-more"]] },
  { name: "qa-side-empty", scene: "flow-side-empty", sel: ".chat-sidebar-empty" },
  { name: "qa-side-gone", scene: "flow-side-gone", sel: ".chat-sidebar-gone", steps: [["click", ".chat-sidebar-tabs button >> nth=1"]], langs: ["zh", "en"] },
  { name: "qa-dir-gone", scene: "flow-dir-gone", sel: "[data-testid=compose-dir-gone]", langs: ["zh", "en"] },
  // 能在原项目续接的家：主按钮「在原项目里继续」+ 次按钮「新开会话」；英文 620 宽看按钮会不会挤掉说明。
  { name: "qa-dir-gone-continue", scene: "flow-dir-gone-continue", sel: "[data-testid=dir-gone-continue]", langs: ["zh", "en"] },
  { name: "qa-dir-gone-continue-620", scene: "flow-dir-gone-continue", size: W620, sel: "[data-testid=dir-gone-continue]", langs: ["en"] },
  { name: "qa-side-error", scene: "flow-side-error", sel: ".chat-sidebar-empty.is-error" },
  // 「在外部终端运行」分组：收起 / 展开并悬停第一条外部会话（出「继续」）/ 英文 620 宽 / 手机展开。
  { name: "qa-side-external", scene: "flow-side-external", sel: "[data-testid=sidebar-external-group]" },
  { name: "qa-side-external-open", scene: "flow-side-external", sel: "[data-testid=sidebar-external-group]", steps: [["click", ".chat-sidebar-external-head"], ["hover", ".chat-sidebar-external .chat-sidebar-item >> nth=0"]] },
  { name: "qa-side-external-620", scene: "flow-side-external", size: W620, sel: "[data-testid=sidebar-external-group]", steps: [["click", ".chat-sidebar-open"], ["tick", 200], ["click", ".chat-sidebar-external-head"]], langs: ["en"] },
  { name: "qa-m-list-external", page: "mobile", scene: "mobile-list-external", size: PHONE, sel: "[data-testid=sidebar-external-continue]", langs: ["zh", "en"] },
  { name: "qa-m-list-ws", page: "mobile", scene: "mobile-list-ws", size: PHONE, sel: ".chat-ws-dir", steps: [["click", ".chat-sidebar-tabs button >> nth=2"]], langs: ["zh", "en"] },
  { name: "qa-m-thinking", page: "mobile", scene: "mobile-tools-kimi-thinking", size: PHONE, sel: ".chat-reasoning" },
  { name: "qa-thinking", scene: "flow-tools-kimi-thinking", size: [900, 700], sel: ".chat-reasoning" },
  { name: "qa-side-done", scene: "pop-idle", sel: ".chat-sidebar-cleanbar", steps: [["click", ".chat-sidebar-tabs button >> nth=1"], ["click", ".chat-sidebar-cleanbar button"]] },
  { name: "qa-side-ws", scene: "flow-plain", sel: ".chat-sidebar-tabs", steps: [["click", ".chat-sidebar-tabs button >> nth=2"]] },
  // 固定常用工作区：工作区页签里固定的那行标图钉；右键第一行看「取消固定」，右键第二行看「固定」。
  { name: "qa-side-ws-pin", scene: "flow-plain", sel: ".chat-sidebar-tabs", steps: [["click", ".chat-sidebar-tabs button >> nth=2"], ["rclick", ".chat-ws-dir-row >> nth=0"], ["tick", 200]] },
  { name: "qa-side-ws-pin2", scene: "flow-plain", sel: ".chat-sidebar-tabs", steps: [["click", ".chat-sidebar-tabs button >> nth=2"], ["rclick", ".chat-ws-dir-row >> nth=1"], ["tick", 200]] },
  { name: "qa-side-ws-undo", scene: "flow-plain", sel: ".chat-sidebar-tabs", steps: [["click", ".chat-sidebar-tabs button >> nth=2"], ["hover", ".chat-ws-dir-row >> nth=1"], ["rclick", ".chat-ws-dir-row >> nth=1"]] },
  { name: "qa-side-filter", scene: "pop-idle", sel: ".sf-menu", steps: [["click", ".chat-sidebar-filter"]] },
  { name: "qa-admin", scene: "flow-plain", params: "admin=done", sel: ".session-admin", langs: ["zh", "en"] },
  { name: "qa-admin-batch", scene: "flow-plain", params: "admin=done", sel: ".sa-batch", steps: [["click", "tbody .sa-col-cb .sa-cb >> nth=0"], ["click", "tbody .sa-col-cb .sa-cb >> nth=1"]] },
  { name: "qa-admin-toast", scene: "flow-plain", params: "admin=done", sel: ".sa-toast", steps: [["click", "tbody .sa-col-cb .sa-cb >> nth=0"], ["click", ".sa-batch .sa-btn-q"]] },
  // 同名的工作区与文件夹：位置菜单分「工作区」「文件夹」两节，位置列带图标（2026-12-06 用户实拍分不出）。
  { name: "qa-admin-ws", scene: "flow-plain", params: "admin=done&ws=dup", sel: ".sa-ws-menu", steps: [["click", ".sa-ws-select"]] },
  { name: "qa-admin-620", scene: "flow-plain", params: "admin=done", size: W620, sel: ".session-admin" },
  // ── 右侧面板 ──
  { name: "qa-md", scene: "flow-md", sel: ".chat-diff-mdview", steps: [["click", ".chat-diff-tree-file:has-text('README.md')"]] },
  { name: "qa-browser", scene: "flow-browser", sel: ".browser-pane", langs: ["zh", "en"] },
  { name: "qa-browser-paused", scene: "flow-browser-paused", sel: ".browser-pane" },
  // 只有 Agent 在控制（没有权限、下载提示）：页签上的绿点、提示条「谁 · 哪一步」。
  { name: "qa-browser-active", scene: "flow-browser-active", sel: ".browser-pane" },
  { name: "qa-browser-idle", scene: "flow-browser-idle", sel: ".browser-pane" },
  { name: "qa-browser-blank", scene: "flow-browser-blank", sel: ".browser-pane" },
  { name: "qa-browser-emu", scene: "flow-browser-emu", sel: ".browser-pane-emu", langs: ["zh", "en"] },
  { name: "qa-browser-emu-menu", scene: "flow-browser-emu", sel: ".browser-pane-emu", steps: [["click", ".browser-pane-bar button[aria-haspopup='menu']"]] },
  { name: "qa-browser-emu-tip", scene: "flow-browser-emu", sel: ".browser-pane-emu", steps: [["hover", ".browser-pane-emu"], ["tick", 900]] },
  { name: "qa-shell", scene: "flow-shell", sel: ".shell-term" },
  // ── 托管终端页签 ──
  // 浅色那张和深色那张除 DEV 角标外逐像素相同，这是产品定的：终端页签整窗恒为深色（styles.css
  // 「终端视图强制深色」，xterm 底色写死深底，浅色主题下只变终端那一块会割裂）。浅色图留着当回归：
  // 哪天有浅色规则漏进终端页签，两张图就会出现差异。
  { name: "qa-term", scene: "flow-term", sel: ".managed-terminal", steps: [["click", ".chat-terminal-toggle"], ["tick", 800]] },
  { name: "qa-term-search", scene: "flow-term", sel: ".term-search", steps: [["click", ".chat-terminal-toggle"], ["tick", 800], ["key", "Control+f"], ["type", ".term-search input", "Read"]] },
  { name: "qa-term-link", scene: "flow-term", sel: ".managed-terminal", steps: [["click", ".chat-terminal-toggle"], ["tick", 800], ["hover", ".managed-terminal .xterm-screen", { position: { x: 520, y: 118 } }], ["tick", 300]] },
  { name: "qa-term-exited", scene: "flow-term-exited", sel: ".managed-terminal-exit-card", steps: [["click", ".chat-terminal-toggle"], ["tick", 800]] },
  { name: "qa-term-clean", scene: "flow-term-clean", sel: ".managed-terminal-exit-card", steps: [["click", ".chat-terminal-toggle"], ["tick", 800]] },
  { name: "qa-term-idle", scene: "flow-term-idle", sel: ".managed-terminal", steps: [["click", ".chat-terminal-toggle"], ["tick", 800]] },
  { name: "qa-term-error", scene: "flow-term-error", sel: ".managed-terminal", steps: [["click", ".chat-terminal-toggle"], ["tick", 800], ["hover", ".managed-terminal"], ["click", ".managed-terminal-actions button >> nth=0"]] },
  { name: "qa-term-approval", scene: "flow-term-approval", sel: ".chat-terminal-approval", steps: [["click", ".chat-terminal-toggle"], ["tick", 800]] },
  // ── 设置窗：更新状态、下拉展开、输入框聚焦、保存失败 ──
  ...["checking", "error", "available", "downloading", "ready"].map((u) => ({ name: "qa-set-update-" + u, scene: "settingswin-about", params: "upd=" + u, size: SETTINGS, sel: ".settings", steps: [["tick", 11000]] })),
  { name: "qa-set-dropdown", scene: "settingswin-general", size: SETTINGS, sel: ".dd-menu", steps: [["click", ".dd > .dd-btn"]] },
  // 代码托管：分区全貌（Git 组 + 平台账号）、找不到 git、账号列表（github.com 与其他平台同列、一个令牌失效）、
  // 添加（默认 GitHub · github.com 浏览器登录、改用令牌、GitLab 只有令牌、Bitbucket）、github.com 设备码进行中。
  // 设置窗只有 460 高，先把那张卡滚进视口。
  { name: "qa-set-hosting", scene: "settingswin-github", size: SETTINGS, sel: "[data-testid=git-tool]", langs: ["zh", "en"] },
  { name: "qa-set-hosting-tall", scene: "settingswin-github", params: "fa=list", size: [900, 1100], sel: "[data-testid=forge-accounts] .forge-mark", langs: ["zh", "en"] },
  { name: "qa-set-git-missing", scene: "settingswin-github", params: "git=missing", size: SETTINGS, sel: "[data-testid=git-tool-missing]", langs: ["zh", "en"] },
  { name: "qa-set-forge-list", scene: "settingswin-github", params: "fa=list", size: SETTINGS, sel: "[data-testid=forge-accounts] .forge-mark", steps: [["eval", FORGE_SCROLL]], langs: ["zh", "en"] },
  { name: "qa-set-forge-add-github", scene: "settingswin-github", size: SETTINGS, sel: "[data-testid=forge-device-start]", steps: [["eval", FORGE_SCROLL], ["click", "[data-testid=forge-empty] button"], ["eval", FORGE_ACTIONS_SCROLL]], langs: ["zh", "en"] },
  { name: "qa-set-forge-add-github-token", scene: "settingswin-github", size: SETTINGS, sel: "[data-testid=forge-token]", steps: [["eval", FORGE_SCROLL], ["click", "[data-testid=forge-empty] button"], ["click", "[data-testid=forge-use-token]"], ["eval", FORGE_ADD_SCROLL]], langs: ["zh", "en"] },
  // 900 宽：设置窗拉宽后的同三种状态（浏览器登录、改用令牌、设备码进行中）。
  { name: "qa-set-forge-add-github-900", scene: "settingswin-github", size: [900, 700], sel: "[data-testid=forge-device-start]", steps: [["eval", FORGE_SCROLL], ["click", "[data-testid=forge-empty] button"], ["eval", FORGE_ACTIONS_SCROLL]], langs: ["zh", "en"] },
  { name: "qa-set-forge-add-github-token-900", scene: "settingswin-github", size: [900, 700], sel: "[data-testid=forge-token]", steps: [["eval", FORGE_SCROLL], ["click", "[data-testid=forge-empty] button"], ["click", "[data-testid=forge-use-token]"], ["eval", FORGE_ADD_SCROLL]], langs: ["zh", "en"] },
  { name: "qa-set-forge-device-900", scene: "settingswin-github", params: "fa=device", size: [900, 700], sel: "[data-testid=forge-code]", steps: [["eval", FORGE_SCROLL]], langs: ["zh", "en"] },
  { name: "qa-set-forge-add", scene: "settingswin-github", size: SETTINGS, sel: "[data-testid=forge-add]", steps: [["eval", FORGE_SCROLL], ["click", "[data-testid=forge-empty] button"], ["click", "[data-testid=forge-add] [role=radio] >> nth=1"], ["eval", FORGE_ADD_SCROLL]], langs: ["zh", "en"] },
  { name: "qa-set-forge-add-bitbucket", scene: "settingswin-github", size: SETTINGS, sel: "[data-testid=forge-add]", steps: [["eval", FORGE_SCROLL], ["click", "[data-testid=forge-empty] button"], ["click", "[data-testid=forge-add] [role=radio] >> nth=3"], ["eval", FORGE_ADD_SCROLL]] },
  { name: "qa-set-forge-device", scene: "settingswin-github", params: "fa=device", size: SETTINGS, sel: "[data-testid=forge-code]", steps: [["eval", FORGE_SCROLL]], langs: ["zh", "en"] },
  // 仓库在 gitlab.com：MR !42、流水线一项失败；没加账号时引导去设置添加。
  { name: "qa-panel-gitlab", scene: "panel-changes", params: "forge=gitlab", size: W620, sel: "[data-testid=scm-pr]", langs: ["zh", "en"] },
  { name: "qa-panel-github-noaccount", scene: "panel-changes", params: "forge=ghnoaccount", size: W620, sel: "[data-testid=forge-connection-notice]", langs: ["zh", "en"] },
  { name: "qa-panel-gitlab-noaccount", scene: "panel-changes", params: "forge=noaccount", size: W620, sel: "[data-testid=forge-connection-notice]", langs: ["zh", "en"] },
  // Codeberg（Gitea / Forgejo）、Bitbucket、Gitee：PR 区块、侧栏角标、标题栏用各自的叫法（宽窗，侧栏与标题栏都在）。
  { name: "qa-panel-codeberg", scene: "panel-changes", params: "forge=codeberg", sel: ".tb-pr" },
  { name: "qa-panel-bitbucket", scene: "panel-changes", params: "forge=bitbucket", sel: ".tb-pr" },
  { name: "qa-panel-gitee", scene: "panel-changes", params: "forge=gitee", sel: ".tb-pr", langs: ["zh", "en"] },
  { name: "qa-panel-gitlab-wide", scene: "panel-changes", params: "forge=gitlab", sel: ".tb-pr" },
  // 标题栏的 PR 胶囊与侧栏角标（面板开着时窄窗会把胶囊收进溢出菜单，用超宽窗拍；chat 场景在这个分支的基线上本来就报错）。
  { name: "qa-title-gitlab", scene: "panel-changes", params: "forge=gitlab", size: [2560, 1440], sel: ".tb-pr" },
  { name: "qa-title-codeberg", scene: "panel-changes", params: "forge=codeberg", size: [2560, 1440], sel: ".tb-pr" },
  { name: "qa-title-bitbucket", scene: "panel-changes", params: "forge=bitbucket", size: [2560, 1440], sel: ".tb-pr" },
  { name: "qa-title-gitee", scene: "panel-changes", params: "forge=gitee", size: [2560, 1440], sel: ".tb-pr" },
  { name: "qa-set-forge-add-gitee", scene: "settingswin-github", size: SETTINGS, sel: "[data-testid=forge-add]", steps: [["eval", FORGE_SCROLL], ["click", "[data-testid=forge-empty] button"], ["click", "[data-testid=forge-add] [role=radio] >> nth=4"], ["eval", FORGE_ADD_SCROLL]] },
  // 查看非 active 账号只换用量视图：账号名、按下态和非 active 用量都要入镜。
  // Agent 页：发图工具没接上（配置文件读不懂），切到 Antigravity CLI 那张卡。
  { name: "qa-set-mcp-unreadable", scene: "settingswin-account", params: "mcp=unreadable", size: [620, 640], sel: "[data-testid=agent-mcp-unreadable-antigravity]", langs: ["zh", "en"], steps: [["click", ".account-agent-switch .dd-btn"], ["click", "[role=option]:has-text('Antigravity CLI')"], ["tick", 300], ["eval", "document.querySelector('[data-testid=agent-mcp-unreadable-antigravity]').scrollIntoView({ block: 'center' })"]] },
  { name: "qa-set-profile-usage", scene: "settingswin-account", size: SETTINGS, sel: ".usage-card-title", steps: [["click", '[data-testid="profile-usage-claude-work"]']], langs: ["zh", "en"] },
  { name: "qa-set-dropdown-sessions", scene: "settingswin-sessions", size: SETTINGS, sel: ".dd-menu", steps: [["click", ".dd > .dd-btn >> nth=1"]] },
  { name: "qa-set-focus", scene: "settingswin-general", params: "proxy=custom", size: SETTINGS, sel: ".settings", steps: [["click", ".main-body input[type=text], .main-body input:not([type])"]] },
  { name: "qa-set-search-focus", scene: "settingswin-general", size: SETTINGS, sel: ".settings", steps: [["click", ".side-search input"]] },
  { name: "qa-set-error", scene: "settingswin-general", params: "fail=1", size: SETTINGS, sel: ".settings-error", steps: [["click", ".pswitch >> nth=1"]], langs: ["zh", "en"] },
  { name: "qa-set-error-remote", scene: "settingswin-remote", params: "fail=1", size: SETTINGS, sel: ".settings-error" },
  { name: "qa-set-kbd", scene: "settingswin-appearance", size: SETTINGS, sel: ".settings", steps: [["keys", "Tab", 4]] },
  { name: "qa-set-hover", scene: "settingswin-general", size: SETTINGS, sel: ".settings", steps: [["hover", ".side-nav .nav-item >> nth=2"]] },
  // 设置搜索的成组显隐：表头行（通知矩阵的列头 / 「防止电脑休眠」）和它名下的子行同进退。
  // 「提醒」命中通知页的分组，「审批」只命中矩阵的一行（要带上列头），都不该留下没有控件的空表头。
  { name: "qa-set-search-alerts", scene: "settingswin-appearance", size: SETTINGS, sel: ".settings", steps: [["type", ".side-search input", "提醒"]] },
  { name: "qa-set-search-sub", scene: "settingswin-general", size: SETTINGS, sel: ".settings", steps: [["type", ".side-search input", "审批"]] },
  { name: "qa-set-en", scene: "settingswin-general", size: SETTINGS, sel: ".settings", langs: ["en"] },
  { name: "qa-set-en-remote", scene: "settingswin-remote", size: SETTINGS, sel: ".settings", langs: ["en"] },
  // 手机预览开关（远程访问卡里绑定网卡下面一行）。
  { name: "qa-set-remote-preview", scene: "settingswin-remote", size: SETTINGS, sel: ".settings", langs: ["zh", "en"] },
  { name: "qa-set-en-sessions", scene: "settingswin-sessions", size: SETTINGS, sel: ".settings", langs: ["en"] },
  // ── 定尺寸窗口的英文（文案最长）──
  ...["shortcuts", "appearance", "notify", "account", "extensions", "about"].map((sec) => ({ name: "qa-set-en-" + sec, scene: "settingswin-" + sec, size: SETTINGS, sel: ".settings", langs: ["en"], themes: ["light"] })),
  ...[1, 2, 3, 4].map((n) => ({ name: "qa-onboarding-en-" + n, scene: "onboarding-" + n, size: [460, 600], langs: ["en"], themes: ["dark"] })),
  { name: "qa-updater-en", scene: "updater-available", size: [400, 500], sel: ".up-notes-body", langs: ["en"], themes: ["light"] },
  { name: "qa-updater-error-en", scene: "updater-error", size: [400, 252], sel: ".up-err", langs: ["en"], themes: ["dark"] },
  { name: "qa-confirm-en", scene: "confirm-danger", size: [420, 132], langs: ["en"] },
  { name: "qa-newsession-en", scene: "newsession-page-full", size: W620, sel: ".nsp-composer", langs: ["en"] },
  { name: "qa-confirm-kbd", scene: "confirm-danger", size: [420, 132], steps: [["key", "Tab"]] },
  { name: "qa-onboarding-hover", scene: "onboarding-1", size: [460, 600], themes: ["light"], steps: [["hover", ".onboarding .btn-primary"]] },
  // ── 其余状态维度：超宽、英文、键盘焦点 ──
  { name: "qa-flow-2560", scene: "flow-states", size: [2560, 1440] },
  { name: "qa-lead-2560", scene: "flow-lead", size: [2560, 1440], sel: ".lead-gate-card", themes: ["light"], steps: [["click", ".dock-workbar .ui-pill"]] },
  { name: "qa-sync-2560", scene: "flow-sync", size: [2560, 1440], sel: ".chat-sync-warn", steps: [["tick", 9000]] },
  // 英文审批卡带「允许并记住」的窄窗：一行放不下时掉行的该是左边的旁支，主按钮和「拒绝」不分开（chat-3）。
  { name: "qa-broker-620", scene: "flow-broker", size: W620, sel: ".chat-approval-actions", langs: ["zh", "en"] },
  { name: "qa-flow-en", scene: "flow-states", langs: ["en"] },
  { name: "qa-flow-ui150", scene: "flow-states", params: "ui=1.5" },
  { name: "qa-question-ui150", scene: "flow-question", params: "ui=1.5", size: W620 },
  { name: "qa-kbd-approval", scene: "chat", steps: [["keys", "Tab", 2]] },
  { name: "qa-kbd-sidebar", scene: "pop-idle", steps: [["click", ".chat-sidebar-search input"], ["keys", "Tab", 2]] },
  { name: "qa-hover-send", scene: "pop-idle", steps: [["type", TA, "hi"], ["hover", ".chat-send-button"]] },
  { name: "qa-nsp-focus", scene: "newsession-page", sel: ".nsp-composer", steps: [["click", ".nsp-input"]] },
  { name: "qa-nsp-en-620", scene: "newsession-page", size: W620, sel: ".nsp-composer", langs: ["en"] },
  { name: "qa-nsp-ws-pin", scene: "newsession-page", steps: [["click", ".nsp-ws-btn"], ["hover", ".nsp-ws-row >> nth=1"], ["tick", 200]] },
  // ── 灵动岛：缩放 150%、悬停 ──
  { name: "qa-island-panel-ui150", scene: "island-panel", params: "ui=1.5", size: [1000, 460], sel: ".island-shell", langs: ["zh", "en"], themes: ["dark"] },
  { name: "qa-island-usage-ui150", scene: "island-usage", params: "ui=1.5", size: [1000, 460], sel: ".island-shell", themes: ["dark"] },
  { name: "qa-island-alert-ui150", scene: "island-alert", params: "ui=1.5", size: [1000, 160], langs: ["zh", "en"], themes: ["dark"] },
  { name: "qa-island-compact-ui150", scene: "island-compact", params: "ui=1.5", size: [1000, 120], themes: ["dark"] },
  { name: "qa-island-panel-hover", scene: "island-panel", size: [700, 300], sel: ".island-shell", themes: ["dark"], steps: [["hover", ".island-shell [role=button], .island-shell button >> nth=1"]] },
  { name: "qa-island-panel-kbd", scene: "island-panel", size: [700, 300], sel: ".island-shell", themes: ["dark"], steps: [["keys", "Tab", 2]] },
  // 翻页前后面板高度要一样：末页只有一条会话、没有会话只有额度页，和三条会话那页、额度页比高度。
  { name: "qa-island-panel-last", scene: "island-panel-last", size: [700, 300], sel: ".island-shell", langs: ["zh", "en"] },
  { name: "qa-island-panel-empty-usage", scene: "island-panel-empty-usage", size: [700, 300], sel: ".island-shell" },
  // 出错提醒带排队的英文版：标题、项目名、详情三段都长，矩阵里只有中文。
  { name: "qa-island-alert-error-en", scene: "island-alert-error", size: [700, 110], sel: ".isl-notch.is-alert", langs: ["en"] },
  // ── 手机页 ──
  { name: "qa-m-model", page: "mobile", scene: "mobile-idle", size: PHONE, sel: ".chat-sheet", steps: [["click", MODEL_BTN]] },
  { name: "qa-m-mode", page: "mobile", scene: "mobile-idle", size: PHONE, sel: ".chat-sheet", steps: [["click", ".chat-compose .chat-mode-button"]] },
  { name: "qa-m-lead-kbd", page: "mobile", scene: "mobile-lead", size: [375, 476], sel: ".lead-gate-card", steps: [["click", ".dock-workbar .ui-pill"], ["click", ".lead-gate-add-note"]] },
  { name: "qa-m-list-hover", page: "mobile", scene: "mobile-list", size: PHONE, sel: ".remote-session-list", langs: ["en"] },
  // 目录已删除的会话：「已完成」列表多过一屏时卡片不许被压扁、标签不许压到下一张卡上（2026-11-18 手机实拍）；点开是只读门卡。
  { name: "qa-m-list-gone", page: "mobile", scene: "mobile-list-gone", size: PHONE, sel: ".chat-sidebar-gone", steps: [["click", ".chat-sidebar-tabs button >> nth=1"]], langs: ["zh", "en"] },
  // 列表卡第二行「最后一句回复」：两行省略、Markdown 符号清掉、没有回复的卡不留空行。
  { name: "qa-m-list-reply", page: "mobile", scene: "mobile-list-reply", size: PHONE, sel: ".chat-sidebar-reply", langs: ["zh", "en"] },
  // 按工作区分组（2026-12-05 用户截图：一行一卡、标题被改动数和状态字挤断）：一组一张卡、未运行会话入口在卡内。
  { name: "qa-m-list-grouped", page: "mobile", scene: "mobile-list-grouped", size: PHONE, sel: ".chat-sidebar-group", langs: ["zh", "en"] },
  // 进行中列表分「工作区」「会话」两节（有虚拟工作区时）：节标题带收起整节、全部折叠、筛选三个钮；
  // 手指碰过工作区组头后（触屏留下 :hover）组头右侧出「新建会话 / 全部完成」。2026-12-07 用户真机截图说这一页按钮小，
  // 之前没有这个场景，量测一直没覆盖到。
  { name: "qa-m-list-sections", page: "mobile", scene: "mobile-list-grouped", params: "ws=dup", size: PHONE, sel: ".chat-sidebar-list-section", langs: ["zh", "en"] },
  { name: "qa-m-list-sections-touched", page: "mobile", scene: "mobile-list-grouped", params: "ws=dup", size: PHONE, sel: ".chat-workspace-head.has-actions", steps: [["hover", ".chat-workspace-head.has-actions >> nth=0"], ["tick", 300]], langs: ["zh"] },
  // 组头 ⋯ 菜单：要贴在按钮下方、不被后面的卡片盖住（祖先带 transform 时 fixed 菜单会错位，2026-12-07 真机）。
  { name: "qa-m-list-group-menu", page: "mobile", scene: "mobile-list-grouped", params: "ws=dup", size: PHONE, sel: ".chat-ws-menu .dd-menu", steps: [["click", ".chat-workspace-actions .chat-sidebar-item-menu >> nth=0"], ["tick", 300]], langs: ["zh"] },
  { name: "qa-m-ipadland-group-menu", page: "mobile", scene: "mobile-chat", size: [1180, 820], sel: ".chat-ws-menu .dd-menu", steps: [["click", ".chat-sidebar .chat-workspace-actions .chat-sidebar-item-menu >> nth=0"], ["tick", 300]], langs: ["zh"], themes: ["dark"] },
  // 不分组长列表：首屏 + 滚到底（滚得动、最后一张卡完整）。
  { name: "qa-m-list-flat-long", page: "mobile", scene: "mobile-list-flat-long", size: PHONE, sel: ".remote-session-list", langs: ["zh"] },
  { name: "qa-m-list-flat-long-end", page: "mobile", scene: "mobile-list-flat-long", size: PHONE, sel: ".remote-session-list", langs: ["zh"], themes: ["light"], steps: [["eval", "document.querySelector('.remote-session-list .chat-sidebar-list').scrollTop = 99999"], ["tick", 200]] },
  { name: "qa-m-dir-gone", page: "mobile", scene: "mobile-dir-gone", size: PHONE, sel: "[data-testid=compose-dir-gone]", langs: ["zh", "en"] },
  { name: "qa-m-dir-gone-continue", page: "mobile", scene: "mobile-dir-gone-continue", size: PHONE, sel: "[data-testid=dir-gone-continue]", langs: ["zh", "en"] },
  { name: "qa-m-slash", page: "mobile", scene: "mobile-idle", size: PHONE, steps: [["type", TA, "/"]], sel: ".chat-sheet" },
  { name: "qa-m-at", page: "mobile", scene: "mobile-idle", size: PHONE, steps: [["type", TA, "@src"], ["tick", 400]], sel: "#chat-at-listbox" },
  { name: "qa-m-add", page: "mobile", scene: "mobile-idle", size: PHONE, steps: [["click", ".chat-attach-button"]], sel: ".chat-sheet" },
  // 对话文字大小：默认 14、最大 24，以及顶栏菜单里的面板（点滑杆中段，后面的对话跟着变大）。
  { name: "qa-m-textsize-default", page: "mobile", scene: "mobile-idle", size: PHONE, sel: ".chat-message" },
  { name: "qa-m-textsize-max", page: "mobile", scene: "mobile-idle", size: PHONE, sel: ".chat-message", steps: [["eval", "document.documentElement.style.setProperty('--m-chat-font', '24')"], ["tick", 200]] },
  { name: "qa-m-textsize-sheet", page: "mobile", scene: "mobile-idle", size: PHONE, sel: ".m-text-size", steps: [["click", ".chat-title-trigger"], ["click", '.chat-title-actions .dd-item:has-text("文字大小")'], ["tick", 400], ["click", ".m-text-size .slider", { position: { x: 150, y: 2 } }], ["tick", 200]] },
  { name: "qa-m-lead", page: "mobile", scene: "mobile-lead", size: PHONE, sel: ".lead-gate-card", langs: ["zh", "en"], steps: [["click", ".dock-workbar .ui-pill"]] },
  { name: "qa-m-lead-open", page: "mobile", scene: "mobile-lead", size: PHONE, sel: ".lead-gate-card", steps: [["click", ".dock-workbar .ui-pill"], ["click", ".lead-gate-more"], ["click", ".lead-gate-option >> nth=1"]] },
  { name: "qa-m-lead-c", page: "mobile", scene: "mobile-lead-c", size: PHONE, sel: ".lead-gate-card", langs: ["zh", "en"], steps: [["click", ".dock-workbar .ui-pill"]] },
  { name: "qa-m-lead-c-reject", page: "mobile", scene: "mobile-lead-c", size: PHONE, sel: ".lead-note-sheet", steps: [["click", ".dock-workbar .ui-pill"], ["click", ".lead-gate-card .is-deny"], ["tick", 400]] },
  { name: "qa-m-lead-panel", page: "mobile", scene: "mobile-lead-c", size: PHONE, sel: ".panel-lead", steps: [["click", ".dock-workbar .ui-pill"]] },
  // 长任务名（真机 IMG_2782：标题占满一行后，进度和关闭钮被挤到第二行，叉漂在中间）。
  { name: "qa-m-lead-panel-longtitle", page: "mobile", scene: "mobile-lead-c", size: PHONE, sel: ".panel-lead", steps: [["click", ".dock-workbar .ui-pill"], ["eval", "document.querySelector('.panel-lead .lead-title-text').textContent = '手机端：设置分层、会话列表分组、对话转终端'"]] },
  ...leadRichShots("qa-m-lead-rich", "mobile-lead-rich", ".dock-workbar .ui-pill", ".panel-lead", { page: "mobile", size: PHONE }),
  // 证据版本是一整句话（真机截图：「证据版本 redteam-3 审查版本：项目非 git 仓库，文档未提交；…」不换行，撑出卡片右边）。
  { name: "qa-m-lead-stale-long-rev", page: "mobile", scene: "mobile-lead-c", size: PHONE, sel: ".panel-lead .lead-stale", steps: [["click", ".dock-workbar .ui-pill"], ["eval", "document.querySelector('.panel-lead .lead-stale-rev').textContent = '证据版本 redteam-3 审查版本：项目非 git 仓库，文档未提交；之后的 R5 修复、排序规则、8.4 调整为自验'"]], themes: ["dark"] },
  { name: "qa-m-lead-long-path", page: "mobile", scene: "mobile-lead-long", size: PHONE, sel: ".lead-sheet .lead-check-text", steps: [["click", ".dock-workbar .ui-pill"]], themes: ["dark"] },
  // 后台任务面板（一条在跑、三条跑完）：面板头两行（标题 + 关闭钮 / 整行分段筛选），转圈是运行绿。
  { name: "qa-m-tasks", page: "mobile", scene: "mobile-tasks", size: PHONE, sel: ".panel-tasks", steps: [["click", ".dock-workbar .ui-pill >> nth=0"]], langs: ["zh", "en"] },
  { name: "qa-m-tasks-430", page: "mobile", scene: "mobile-tasks", size: [430, 932], sel: ".panel-tasks", steps: [["click", ".dock-workbar .ui-pill >> nth=0"]] },
  { name: "qa-m-tasks-done", page: "mobile", scene: "mobile-tasks", size: PHONE, sel: ".panel-tasks", steps: [["click", ".dock-workbar .ui-pill >> nth=0"], ["click", ".chat-task-filter button >> nth=2"]], themes: ["dark"] },
  { name: "qa-m-subagents", page: "mobile", scene: "mobile-tasks", size: PHONE, sel: ".panel-tasks", steps: [["click", ".dock-workbar .ui-pill >> nth=1"]], themes: ["dark"] },
  { name: "qa-m-approval-kbd", page: "mobile", scene: "mobile-chat", size: [375, 476], sel: ".chat-approval-actions", steps: [["click", TA]] },
  { name: "qa-m-settings-on", page: "mobile", scene: "mobile-settings", params: "on=1", size: PHONE, sel: ".pswitch.on", langs: ["zh", "en"] },
  // 设置分层（2026-12-05）：首页导航行推进去的两种子页——某家的账号与用量、外观三选一。
  { name: "qa-m-settings-usage", page: "mobile", scene: "mobile-settings", size: PHONE, sel: ".remote-settings-subpage", langs: ["zh", "en"], steps: [["click", ".remote-settings-nav:has-text(\"Claude\")"], ["tick", 400]] },
  { name: "qa-m-settings-theme", page: "mobile", scene: "mobile-settings", size: PHONE, sel: ".remote-settings-subpage", langs: ["zh"], steps: [["click", ".remote-settings-nav >> nth=0"], ["tick", 400]] },
  { name: "qa-m-settings-textsize", page: "mobile", scene: "mobile-settings", size: PHONE, sel: ".remote-settings-subpage", langs: ["zh"], steps: [["click", ".remote-settings-nav >> nth=1"], ["tick", 400]] },
  // 手机子任务整页：点子任务卡推进整页（结论 + 完整过程一起滚），已结束与在跑各一张。
  // 子任务行与正文左对齐（IMG_2788）；子任务面板点一行进同一个整页。
  { name: "qa-m-subagent-align", page: "mobile", scene: "mobile-tools-claude-agents", size: PHONE, sel: ".chat-subagent", steps: [...OPEN_FOLDS] },
  { name: "qa-m-subagents-open", page: "mobile", scene: "mobile-tools-codex-agents-running", size: PHONE, sel: ".m-subagent-page", steps: [["click", ".dock-workbar .ui-pill:has-text(\"子任务\")"], ["click", ".panel-tasks .chat-task-row >> nth=0"], ["tick", 500]], themes: ["dark"] },
  { name: "qa-m-subagent-page", page: "mobile", scene: "mobile-tools-claude-agents", size: PHONE, sel: ".m-subagent-page", steps: [...OPEN_FOLDS, ["click", ".chat-subagent > summary >> nth=0"], ["tick", 500]] },
  { name: "qa-m-subagent-page-running", page: "mobile", scene: "mobile-tools-codex-agents-running", size: PHONE, sel: ".m-subagent-page", steps: [["click", ".chat-subagent > summary >> nth=0"], ["tick", 500]] },
  // Lead 关卡卡片的矮屏：SE 键盘态（375×376）正在写意见 / 焦点在输入框，以及横屏。标题吸顶、选项行 44。
  { name: "qa-m-lead-kbd-se", page: "mobile", scene: "mobile-lead", size: [375, 376], sel: ".lead-gate-card", steps: [["click", ".dock-workbar .ui-pill"], ["click", ".lead-gate-add-note"]] },
  { name: "qa-m-lead-se", page: "mobile", scene: "mobile-lead", size: [375, 376], sel: ".lead-gate-card", steps: [["click", ".dock-workbar .ui-pill"]] },
  { name: "qa-m-lead-land", page: "mobile", scene: "mobile-lead", size: [812, 375], sel: ".lead-gate-card", steps: [["click", ".dock-workbar .ui-pill"]] },
  // 问答卡的矮屏（横屏）：选项行不被压到 44 以下。
  { name: "qa-m-question-land", page: "mobile", scene: "mobile-question", size: [812, 375], sel: ".chat-approval-options" },
  // 有任务在跑时的输入框底栏（多一个中断钮）：375 宽下权限模式文字要完整，中英各一。
  { name: "qa-m-running", page: "mobile", scene: "mobile-tasks", size: PHONE, sel: ".chat-mode-button", langs: ["zh", "en"] },
  // 「更改」页点开一个文件的 diff。
  { name: "qa-m-diff", page: "mobile", scene: "mobile-changes", size: PHONE, sel: ".chat-diff-iconbtn", steps: [["click", ".scm-row-main"]] },
  // 「更改」页滚到底 + 模拟安全区（上 47 下 34，iPhone 全面屏）：最后一行要停在 home 横条上方。
  // 品红条是场景自己画的 home 横条区域（真机上是系统画的），只为在图上看清最后一行有没有被压住。
  { name: "qa-m-changes-safe", page: "mobile", scene: "mobile-changes", size: PHONE, sel: ".scm-row", themes: ["dark"], safeArea: { top: 47, bottom: 34, left: 0, right: 0 },
    steps: [["wait", ".scm-row"], ["eval", "(() => { const s = document.querySelector('.scm'); s.scrollTop = s.scrollHeight; const bar = document.createElement('div'); bar.style.cssText = 'position:fixed;left:0;right:0;bottom:0;height:34px;background:rgba(255,0,255,.35);pointer-events:none;z-index:99999'; document.body.appendChild(bar); })()"]] },
  // 桌面浏览器开远程页（≥700 宽走宽屏布局）：顶栏标题一行排、无按钮边框；新建会话页内容居中（2026-12-05 用户实拍 1441×938）。
  // 手机顶栏右边三枚圆钮（对话页「在终端中继续」/ 终端页「在对话中继续」）：标题不压按钮。
  { name: "qa-m-bar-chat", page: "mobile", scene: "mobile-chat", size: PHONE, sel: ".chat-bar", langs: ["zh"] },
  { name: "qa-m-bar-cli", page: "mobile", scene: "mobile-cli", size: PHONE, sel: ".chat-bar", langs: ["zh"], steps: [["tick", 800]] },
  { name: "qa-m-wide-chat", page: "mobile", scene: "mobile-chat", size: [1441, 938], sel: ".chat-title-trigger", langs: ["zh"] },
  { name: "qa-m-wide-new", page: "mobile", scene: "mobile-chat", size: [1441, 938], sel: ".nsp-phone .nsp-composer", langs: ["zh"], steps: [["click", ".chat-sidebar-new"]] },
  // ── 对话会话的新时间线（只读日志条目，样例 src/test/journalSamples.ts）：每类条目一条，拉高视口一屏拍完。
  // 改行组件或展示组件前后各拍一份逐像素比（第四期 F6 改写就是这样验的）。
  { name: "qa-journal", scene: "journal", size: [1100, 4200], sel: ".chat-scroll .turn-fold, .chat-scroll .chat-tool", langs: ["zh", "en"] },
  { name: "qa-journal-open", scene: "journal", size: [1100, 5200], sel: ".chat-scroll .turn-fold, .chat-scroll .chat-tool", steps: [...OPEN_FOLDS, ["tick", 400]] },
  { name: "qa-journal-620", scene: "journal", size: [620, 5600], sel: ".chat-scroll .turn-fold, .chat-scroll .chat-tool", themes: ["light"] },
  { name: "qa-journal-fold", scene: "journal-fold", size: [1100, 3600], sel: ".chat-scroll", themes: ["dark"] },
  { name: "qa-journal-waiting", scene: "journal-waiting", size: [1100, 4200], sel: ".chat-scroll .turn-fold, .chat-scroll .chat-tool", themes: ["light"] },
];
