import FeatureGrid from "@/components/FeatureGrid";
import Reveal from "@/components/Reveal";
import CtaBand from "@/components/CtaBand";
import AccountCard, { type AcctRow } from "@/components/AccountCard";
import CheckItem from "@/components/CheckItem";
import { MenuButtonsMock } from "@/components/screenshots";
import DemoFrame from "@/components/DemoFrame";
import AgentMatrix from "@/components/AgentMatrix";
import { type Lang } from "@/lib/i18n";
import { getLatestRelease } from "@/lib/release";

type Sec = { eyebrow: string; title: string; body: string; checks: string[] };

type Content = {
  head: { eyebrow: string; title: string; lead: (tag?: string) => string };
  overview: { eyebrow: string; title: string };
  matrixHead: { eyebrow: string; title: string; lead: string };
  s4: Sec;
  panel: Sec;
  mobile: Sec;
  s5: Sec;
  moreHead: { eyebrow: string; title: string };
  more: { title: string; body: string }[];
  acctHead: { eyebrow: string; title: string; lead: string };
  acct1: { title: string; body: string; rows: AcctRow[] };
  acct2: { title: string; body: string; rows: AcctRow[] };
  proxyHead: { eyebrow: string; title: string; lead: string };
  proxy: { title: string; body: string }[];
  platHead: { eyebrow: string; title: string };
  win: { title: string; body: string; checks: string[] };
  mac: { title: string; body: string; checks: string[] };
};

const CONTENT: Record<Lang, Content> = {
  zh: {
    head: {
      eyebrow: "功能",
      title: "功能",
      lead: (tag) => `这一页按用途列出当前版本${tag ? `（${tag}）` : ""}的主要功能，以及各家 Agent 各自支持哪些。`,
    },
    overview: { eyebrow: "概览", title: "主要功能" },
    matrixHead: {
      eyebrow: "Agent 能力",
      title: "各家 Agent 的支持情况",
      lead: "各家 CLI 支持的能力不完全一样，例如对话界面下能不能在卡片回答提问、能不能读额度、能不能保存多个账号或配 API 中转。下表与说明按源码声明逐项列出。",
    },
    s5: {
      eyebrow: "终端菜单",
      title: "终端菜单显示成按钮",
      body: "CLI 在终端里弹出的交互菜单，比如信任目录、恢复长会话、选择模型，Meowo 会识别出来，在对话窗里显示成按钮。点按钮等于在终端里按了对应的键。",
      checks: ["启动时的信任目录、恢复长会话等确认，点按钮选择", "按菜单当前的光标位置计算要发的按键，菜单首尾循环时也不会选错", "命令审批卡显示完整命令，可以允许或拒绝", "输入 /model 这类命令后弹出的菜单，也会显示成按钮"],
    },
    moreHead: { eyebrow: "其他", title: "其他功能" },
    more: [
      { title: "多目录工作区", body: "可以把多个项目文件夹归入同一个工作区，在「更改」和「文件」里统一查看，也支持在手机端新建工作区。" },
      { title: "协作与子任务", body: "主会话可以拆分并调度多个子任务并行推进，在侧栏和右侧面板查看每个子任务的进度、对话和结果。" },
      { title: "公共记忆", body: "在「设置 → 记忆」里按项目或工作区检索、批量确认、归档或遗忘记忆，对话里会标注当前引用了哪几条。" },
      { title: "外观与灵动岛", body: "支持深色、浅色或跟随系统，界面缩放和对话内容宽度可调；回合结束后会自动折叠过程消息，只留最终回答。也可在「设置 → 外观」隐藏灵动岛。" },
      { title: "集成与 Git 分支", body: "在「设置 → 集成」里登录 GitHub，或添加 GitLab、Gitea、Bitbucket、Gitee 令牌，不依赖本机 gh 即可评审和合并 PR；「更改」支持历史提交、file blame 与分支管理。" },
      { title: "外部会话与试用版通道", body: "自己在终端里开的外部会话默认隐藏，可在「设置 → 会话 → 显示外部会话」打开；想提前试用新功能可在「设置 → 关于 → 接收试用版」切换。另有防止休眠、通知（含 Bark）与诊断日志导出。" },
    ],
    s4: {
      eyebrow: "对话窗口",
      title: "对话窗口",
      body: "默认以对话界面新建会话，选 Agent、工作区和模型即可开始；也支持在已有对话里原地切换 Agent、账号和模型（桌面与手机均支持）。",
      checks: ["工具调用折叠成一行，展开看完整输入输出；子任务有自己的时间线与进度", "审批卡写明会动到什么，如工作区外路径、删除文件、联网", "7 家深度档均支持在对话界面回答提问卡（Claude Code、Kimi 也支持终端会话）", "可粘贴图片、截图批注；新会话草稿与附件自动保存", "斜杠命令自动补全，长对话右侧有消息导航", "会话运行在托管终端里，可随时切到终端视图操作"],
    },
    panel: {
      eyebrow: "右侧面板",
      title: "右侧面板",
      body: "对话窗右侧是一排页签：更改、文件、终端、浏览器。页签可以拖动排序，右键可以批量关闭。每个会话记得自己开过哪些页签，会话结束或标记完成后，它打开的终端和浏览器会一起关闭。",
      checks: [
        "「更改」页签显示 diff 与新旧行号，可写行内评论、查历史提交与文件 blame，并在「分支」新建/切换/清理分支",
        "「文件」页签支持浏览、预览、新建/重命名/删除与直接编辑保存（Ctrl+S / ⌘S）",
        "可在会话目录里开多个终端；关闭仍有程序运行的终端会先确认",
        "浏览器有地址栏、前进后退和缩放；对话里的 localhost 链接直接在面板里打开",
        "Claude Code、Codex、Kimi、Antigravity CLI 和 OpenCode 均可操作此浏览器，随时可点「接管」或在设置里关闭",
        "快捷键：Ctrl+Shift+G / ⌘⇧G 更改，Ctrl+Shift+E / ⌘⇧E 文件，Ctrl+Shift+B / ⌘⇧B 显隐右侧面板，Ctrl+T / ⌘T 新建浏览器，Ctrl+` / ⌘` 终端",
      ],
    },
    mobile: {
      eyebrow: "移动端",
      title: "手机远程与 P2P 直连",
      body: "在「设置 → 移动端」开启远程访问后扫码配对，无需安装 App；提供局域网 / Tailscale 和 P2P 直连 / 自建中转两种路径。",
      checks: [
        "在手机上处理命令审批与 Agent 提问，也可切换 Agent、账号和模型",
        "新建工作区、新建或分叉会话，在输入框里用 @ 引用文件",
        "查看托管终端画面、改动与手机预览（localhost 页面）",
        "在「设置 → 通知」配置 Bark（iPhone App）推送，会话需要你时及时提醒",
        "在「设置 → 移动端 → 高级」管理端口、绑定网卡、P2P 直连与 TURN 中转分享链接",
        "在手机上开关防休眠和推送，导出对话或添加到主屏幕",
      ],
    },
    acctHead: {
      eyebrow: "账号",
      title: "账号与 API 中转",
      lead: "Claude Code、Codex、Kimi、OpenCode 与 Grok 支持多个官方账号；除 Qwen Code 外，其余 6 家深度档均支持 API 中转。Antigravity CLI 只有一个官方账号，但支持与 API 中转互切且共享对话历史；额度读数方面，Antigravity 仅限 Windows，OpenCode 仅限 OpenCode Go。",
    },
    acct1: { title: "多个官方账号", body: "Claude Code、Codex、Kimi、OpenCode 与 Grok 可保存多个独立账号。切换时，Claude Code、Codex 和 Kimi 会询问运行中的会话是否一起切过去（Grok 跨账号不迁移会话）。", rows: [{ av: "工", bg: "#d97757", name: "Claude · 工作", badge: "使用中", cls: "on" }, { av: "个", bg: "#5b8db8", name: "Claude · 个人", badge: "切换到此账号", cls: "off" }] },
    acct2: { title: "API 中转", body: "支持 Claude Code、Codex、Kimi（新版 CLI）、Antigravity CLI、OpenCode 与 Grok。填入中转地址、模型名和密钥即可启用；官方账号与中转互斥，中转下官方额度不适用。", rows: [{ av: "↳", bg: "#7a5bb8", name: "Antigravity · 中转", badge: "中转", cls: "relay" }, { av: "官", bg: "#0f9e78", name: "Claude Code · 官方账号", badge: "官方", cls: "on" }] },
    proxyHead: { eyebrow: "网络与代理", title: "代理设置", lead: "可以设置一个默认代理，也可以给每家 Agent 单独设置。Meowo 查询用量、安装 CLI 和启动会话时，都会使用对应的代理。" },
    proxy: [
      { title: "默认代理", body: "可选直连、跟随系统环境变量或自定义代理。没有单独设置的 Agent 使用默认代理。" },
      { title: "按 Agent 设置", body: "每家 Agent 可以用不同的代理，也可以设为直连。" },
      { title: "支持的格式", body: "支持 HTTP 代理和带认证的代理，包括 host:port:user:pass 写法。只有 Kimi 和 Antigravity CLI 支持 SOCKS，给其他几家填 SOCKS 代理时会提示不支持。" },
    ],
    platHead: { eyebrow: "平台", title: "Windows 与 macOS 上的灵动岛" },
    win: { title: "Windows", body: "灵动岛是屏幕顶部的一条胶囊，显示哪些会话在运行、哪些在等你。", checks: ["点击展开面板，查看会话和各家额度", "会话需要你时弹出提醒，点头像打开那个会话", "极简模式下只留一条细线，鼠标移上去恢复成胶囊"] },
    mac: { title: "macOS", body: "有刘海的 Mac 上，灵动岛围在刘海周围；没有刘海时，它在菜单栏里。", checks: ["有刘海时，额度和会话头像分别在刘海两侧", "没有刘海时，点菜单栏图标会在下方弹出面板", "菜单栏图标是一双会动的眼睛，旁边显示最需要处理的会话"] },
  },
  en: {
    head: {
      eyebrow: "Features",
      title: "Features",
      lead: (tag) => `This page lists the features in the current release${tag ? ` (${tag})` : ""} by area, and what each agent supports.`,
    },
    overview: { eyebrow: "Overview", title: "Main features" },
    matrixHead: {
      eyebrow: "Agent support",
      title: "What each agent supports",
      lead: "The CLIs don't all support the same features, such as question cards in chat view, quota readouts, multiple accounts or API relay. The table and notes below reflect each plugin's declared capabilities.",
    },
    s5: {
      eyebrow: "Terminal menus",
      title: "Terminal menus as buttons",
      body: "When a CLI shows an interactive menu in the terminal, such as trusting a folder, resuming a long session or picking a model, Meowo recognizes it and shows it as buttons in the chat window. Clicking a button sends the same keys you would press in the terminal.",
      checks: ["Startup prompts such as trusting a folder or resuming a long session are answered with a button", "The keys to send are worked out from the menu's current cursor position, so menus that wrap around don't pick the wrong item", "Approval cards show the full command, and you can allow or deny it", "Menus that appear after commands like /model also show up as buttons"],
    },
    moreHead: { eyebrow: "Other", title: "Other features" },
    more: [
      { title: "Multi-folder workspaces", body: "Group multiple folders into one workspace, inspect Changes and Files across folders, and create workspaces from mobile." },
      { title: "Collaboration & subtasks", body: "Main sessions can dispatch and coordinate subtasks in parallel, with progress, chat and results in the sidebar and right panel." },
      { title: "Shared memory", body: "Search, batch-approve, archive or forget memories by project or workspace under Settings → Memory, and see which ones each chat referenced." },
      { title: "Appearance & island", body: "Dark, light or follow system, plus UI scale and chat width. Finished turns fold automatically to keep the final reply clear. You can also hide the island under Settings → Appearance." },
      { title: "Integrations & Git branches", body: "Sign in to GitHub or add GitLab, Gitea, Bitbucket or Gitee tokens under Settings → Integrations to review and merge PRs without local gh. Changes adds commit history, file blame and branch management." },
      { title: "External sessions & beta channel", body: "External terminal sessions are hidden by default; enable them under Settings → Sessions → Show external sessions. Opt into beta builds under Settings → About → Get beta versions. Also includes keep-awake, Bark push and diagnostic logs." },
    ],
    s4: {
      eyebrow: "Chat window",
      title: "Chat window",
      body: "New sessions open in chat view by default: pick an agent, workspace and model. You can also switch agent, account and model in place inside an existing chat (desktop and mobile).",
      checks: ["Tool calls fold into one line; expand for full input/output. Subtasks have their own timeline", "Approval cards state what the command touches, such as paths outside the workspace, deletions or network", "All seven deep-tier agents support question cards in chat view (Claude Code and Kimi also in terminal)", "Paste images and annotate screenshots; new-session drafts and attachments save automatically", "Slash command completion and a message navigator for long chats", "Sessions run in a managed terminal; switch to the terminal view anytime"],
    },
    panel: {
      eyebrow: "Right panel",
      title: "Right panel",
      body: "The right side of the chat window holds a row of tabs: Changes, Files, Terminal and Browser. Drag tabs to reorder them, or right-click to close several at once. Each session remembers which tabs it had open, and the terminals and browsers it opened close when the session ends or is marked done.",
      checks: [
        "Changes shows diffs with old/new line numbers, line comments, commit history, file blame and branch create/switch/cleanup",
        "Files supports browsing, previewing, creating/renaming/trashing and in-place editing (Ctrl+S / ⌘S)",
        "Open several terminals in the session folder; closing one with a running program asks first",
        "Browser has address bar, back/forward and zoom; localhost links in chat open directly in the panel",
        "Claude Code, Codex, Kimi, Antigravity CLI and OpenCode can drive the panel browser; click Take over or disable it in Settings anytime",
        "Shortcuts: Ctrl+Shift+G / ⌘⇧G Changes, Ctrl+Shift+E / ⌘⇧E Files, Ctrl+Shift+B / ⌘⇧B toggle panel, Ctrl+T / ⌘T new Browser tab, Ctrl+` / ⌘` Terminal",
      ],
    },
    mobile: {
      eyebrow: "Mobile",
      title: "Phone access & P2P direct",
      body: "Turn on remote access under Settings → Mobile and scan the QR code to open Meowo in your phone browser with no app install, over LAN / Tailscale or P2P direct / self-hosted relay.",
      checks: [
        "Handle approvals and questions, and switch agent, account or model on your phone",
        "Create workspaces, start or fork sessions, and reference files with @",
        "View the managed terminal, changes and phone preview for localhost pages",
        "Enable Bark push (iPhone app) under Settings → Notifications",
        "Configure port, bind interface, P2P direct service and TURN relay share link under Settings → Mobile → Advanced",
        "Toggle keep-awake and push, export chats or add to your home screen",
      ],
    },
    acctHead: {
      eyebrow: "Accounts",
      title: "Accounts and API relay",
      lead: "Claude Code, Codex, Kimi, OpenCode and Grok support multiple official accounts. Six deep-tier agents (all except Qwen Code) support API relay. Antigravity CLI keeps one official login that shares conversations with API relay; quota readouts cover Windows for Antigravity and OpenCode Go for OpenCode.",
    },
    acct1: { title: "Several official accounts", body: "Supported on Claude Code, Codex, Kimi, OpenCode and Grok. When switching, Claude Code, Codex and Kimi ask whether running sessions should switch too (Grok does not migrate sessions across accounts).", rows: [{ av: "W", bg: "#d97757", name: "Claude · Work", badge: "In use", cls: "on" }, { av: "P", bg: "#5b8db8", name: "Claude · Personal", badge: "Switch to this", cls: "off" }] },
    acct2: { title: "API relay", body: "Supported on Claude Code, Codex, Kimi (modern CLI), Antigravity CLI, OpenCode and Grok. Fill in the relay address, model name and key; official account and relay are mutually exclusive, and official quota doesn't apply while using a relay.", rows: [{ av: "↳", bg: "#7a5bb8", name: "Antigravity · Relay", badge: "Relay", cls: "relay" }, { av: "O", bg: "#0f9e78", name: "Claude Code · Official", badge: "Official", cls: "on" }] },
    proxyHead: { eyebrow: "Network & proxy", title: "Proxy settings", lead: "Set one default proxy, or set one per agent. Meowo uses the matching proxy when it checks usage, installs a CLI and starts sessions." },
    proxy: [
      { title: "Default proxy", body: "Choose direct, follow the system environment variables, or a custom proxy. Agents without their own setting use the default." },
      { title: "Per agent", body: "Each agent can use a different proxy or connect directly." },
      { title: "Supported formats", body: "HTTP proxies and authenticated proxies are supported, including the host:port:user:pass form. Only Kimi and Antigravity CLI support SOCKS; if you enter a SOCKS proxy for the others, Meowo tells you it isn't supported." },
    ],
    platHead: { eyebrow: "Platform", title: "The island on Windows and macOS" },
    win: { title: "Windows", body: "The island is a pill at the top of the screen showing which sessions are running and which are waiting for you.", checks: ["Click it to open a panel with sessions and each agent's quota", "When a session needs you, an alert appears; click the icon to open that session", "Minimal mode leaves a thin strip; move the mouse over it to bring the pill back"] },
    mac: { title: "macOS", body: "On a Mac with a notch, the island sits around the notch. Without a notch, it lives in the menu bar.", checks: ["With a notch, quota and session icons sit on either side of it", "Without a notch, clicking the menu-bar icon opens a panel below it", "The menu-bar icon is a pair of animated eyes, next to the session that most needs attention"] },
  },
};

export default async function FeaturesContent({ lang }: { lang: Lang }) {
  const release = await getLatestRelease();
  const c = CONTENT[lang];
  return (
    <main>
      <section className="pagehead">
        <div className="container">
          <span className="eyebrow">{c.head.eyebrow}</span>
          <h1 className="h1">{c.head.title}</h1>
          <p className="lead">{c.head.lead(release?.tag)}</p>
        </div>
      </section>

      {/* 五家 Agent 能力对照（首页「看能力对照」跳到这里） */}
      <section className="section-sm" id="agents">
        <div className="container">
          <div className="section-head">
            <span className="eyebrow">{c.matrixHead.eyebrow}</span>
            <h2 className="h1">{c.matrixHead.title}</h2>
            <p className="lead">{c.matrixHead.lead}</p>
          </div>
          <AgentMatrix lang={lang} />
        </div>
      </section>

      {/* 灵动岛演示：iframe 里是应用真实的灵动岛组件 + 假数据（app/src/demo/IslandStage.tsx） */}
      <section className="section-sm">
        <div className="container">
          <Reveal>
            <div className="stage">
              <DemoFrame lang={lang} />
            </div>
          </Reveal>
        </div>
      </section>

      {/* 特性网格 */}
      <section className="section">
        <div className="container">
          <div className="section-head">
            <span className="eyebrow">{c.overview.eyebrow}</span>
            <h2 className="h1">{c.overview.title}</h2>
          </div>
          <FeatureGrid lang={lang} />
        </div>
      </section>

      {/* 对话窗口 */}
      <section className="section section-sunken">
        <div className="container">
          <div className="split">
            <div className="split-text">
              <span className="eyebrow">{c.s4.eyebrow}</span>
              <h2 className="h2">{c.s4.title}</h2>
              <p className="lead">{c.s4.body}</p>
              <ul className="checklist">
                {c.s4.checks.map((x) => <CheckItem key={x}>{x}</CheckItem>)}
              </ul>
            </div>
            <div className="split-media">
              {/* 对话窗口演示：iframe 里是应用真实的 ChatWindow + 假会话（app/src/demo/chatEmbed.tsx） */}
              <DemoFrame lang={lang} page="chat" />
            </div>
          </div>
        </div>
      </section>

      {/* 右侧面板：演示 1180 宽，整宽大图 + 要点排在图下 */}
      <section className="section">
        <div className="container">
          <div className="section-head">
            <span className="eyebrow">{c.panel.eyebrow}</span>
            <h2 className="h1">{c.panel.title}</h2>
            <p className="lead">{c.panel.body}</p>
          </div>
          <Reveal>
            <div className="stage wide-demo">
              {/* iframe 里是真实 ChatWindow，右侧面板开着更改页签（app/src/demo/panelEmbed.tsx） */}
              <DemoFrame lang={lang} page="panel" />
            </div>
          </Reveal>
          <ul className="checklist wide-checks">
            {c.panel.checks.map((x) => <CheckItem key={x}>{x}</CheckItem>)}
          </ul>
        </div>
      </section>

      {/* 手机远程 */}
      <section className="section section-sunken">
        <div className="container">
          <div className="split rev">
            <div className="split-media">
              {/* iframe 里是手机远程页的真实布局（app/src/demo/mobileEmbed.tsx） */}
              <div className="phone-shell">
                <DemoFrame lang={lang} page="mobile" />
              </div>
            </div>
            <div className="split-text">
              <span className="eyebrow">{c.mobile.eyebrow}</span>
              <h2 className="h2">{c.mobile.title}</h2>
              <p className="lead">{c.mobile.body}</p>
              <ul className="checklist">
                {c.mobile.checks.map((x) => <CheckItem key={x}>{x}</CheckItem>)}
              </ul>
            </div>
          </div>
        </div>
      </section>

      {/* 菜单按钮化 */}
      <section className="section">
        <div className="container">
          <div className="split rev">
            <div className="split-media">
              <MenuButtonsMock lang={lang} />
            </div>
            <div className="split-text">
              <span className="eyebrow">{c.s5.eyebrow}</span>
              <h2 className="h2">{c.s5.title}</h2>
              <p className="lead">{c.s5.body}</p>
              <ul className="checklist">
                {c.s5.checks.map((x) => <CheckItem key={x}>{x}</CheckItem>)}
              </ul>
            </div>
          </div>
        </div>
      </section>

      {/* 账号 / 中转 */}
      <section className="section section-sunken">
        <div className="container">
          <div className="section-head">
            <span className="eyebrow">{c.acctHead.eyebrow}</span>
            <h2 className="h1">{c.acctHead.title}</h2>
            <p className="lead">{c.acctHead.lead}</p>
          </div>
          <div className="accounts">
            {[c.acct1, c.acct2].map((card) => (
              <Reveal key={card.title}>
                <AccountCard title={card.title} body={card.body} rows={card.rows} />
              </Reveal>
            ))}
          </div>
        </div>
      </section>

      {/* 代理 */}
      <section className="section">
        <div className="container">
          <div className="section-head">
            <span className="eyebrow">{c.proxyHead.eyebrow}</span>
            <h2 className="h1">{c.proxyHead.title}</h2>
            <p className="lead">{c.proxyHead.lead}</p>
          </div>
          <div className="grid grid-3">
            {c.proxy.map((p) => (
              <Reveal key={p.title}>
                <div className="fcard">
                  <h3>{p.title}</h3>
                  <p>{p.body}</p>
                </div>
              </Reveal>
            ))}
          </div>
        </div>
      </section>

      {/* 更多细节 */}
      <section className="section section-sunken">
        <div className="container">
          <div className="section-head">
            <span className="eyebrow">{c.moreHead.eyebrow}</span>
            <h2 className="h1">{c.moreHead.title}</h2>
          </div>
          <div className="grid grid-3">
            {c.more.map((m) => (
              <Reveal key={m.title}>
                <div className="fcard">
                  <h3>{m.title}</h3>
                  <p>{m.body}</p>
                </div>
              </Reveal>
            ))}
          </div>
        </div>
      </section>

      {/* 平台差异 */}
      <section className="section">
        <div className="container">
          <div className="section-head">
            <span className="eyebrow">{c.platHead.eyebrow}</span>
            <h2 className="h1">{c.platHead.title}</h2>
          </div>
          <div className="grid grid-2">
            {[c.win, c.mac].map((pl) => (
              <Reveal key={pl.title}>
                <div className="fcard plat-card">
                  <h3>{pl.title}</h3>
                  <p>{pl.body}</p>
                  <ul className="checklist">
                    {pl.checks.map((x) => <CheckItem key={x}>{x}</CheckItem>)}
                  </ul>
                </div>
              </Reveal>
            ))}
          </div>
        </div>
      </section>

      <CtaBand lang={lang} />
    </main>
  );
}
