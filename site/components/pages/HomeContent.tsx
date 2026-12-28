import Link from "next/link";
import { REPO } from "@/lib/site";
import { getLatestRelease, getReleaseStats } from "@/lib/release";
import { withLang, type Lang } from "@/lib/i18n";
import { ArrowRightIcon, GitHubIcon } from "@/components/icons";
import DownloadButton from "@/components/DownloadButton";
import Reveal from "@/components/Reveal";
import CtaBand from "@/components/CtaBand";
import DemoFrame from "@/components/DemoFrame";
import Mascot, { type EyesCue, type EyesTone } from "@/components/Mascot";
import { AgentLogo, type ProviderId } from "@/components/SupportedAgents";

// 首页（2026-11-09 用户定的第二版方向）：
// - 主张是「完整工作台」，灵动岛是招牌视觉；
// - 内容按「一天里多开 AI 编程」的时间线讲，每一格配应用里的真实界面；
// - 视觉保留深色，灵动岛那双眼睛做贯穿全站的吉祥物（Mascot = 真实 Eyes 组件），
//   每个时间点的表情跟着那一刻的状态走，状态色参与配色，不再用打勾清单。
// 只写当前已发版的能力；各家 Agent 能力差异务必如实写明具体是哪几家及平台/条件范围。

/** 时间线一格的状态色：运行中 / 等你处理 / 跑完 / 额度告急。 */
type NodeTone = "run" | "warn" | "done" | "err";
type Demo = "chat" | "island-alert" | "mobile" | "panel";
type Node = {
  time: string;
  tone: NodeTone;
  eyes: { tone: EyesTone; cue?: EyesCue; quota?: number; busy?: boolean };
  label: string;
  title: string;
  body: string;
  demo?: Demo;
};

type Content = {
  hero: { eyebrow: string; h1a: string; accent: string; lead: string; github: string; note: string; works: string };
  day: { eyebrow: string; title: string; lead: string };
  nodes: Node[];
  agents: { eyebrow: string; title: string; body: string; more: string };
  trust: { eyebrow: string; title: string; cells: { big: string; title: string; body: string }[]; releases: (count: number, since: string, prereleaseCount: number) => { big: string; title: string; body: string } };
  platHead: { eyebrow: string; title: string };
  plats: { title: string; body: string }[];
  more: string;
};

const AGENTS: { id: ProviderId; name: string }[] = [
  { id: "claude", name: "Claude Code" },
  { id: "codex", name: "Codex" },
  { id: "kimi", name: "Kimi Code" },
  { id: "antigravity", name: "Antigravity CLI" },
  { id: "opencode", name: "OpenCode" },
];

const CONTENT: Record<Lang, Content> = {
  zh: {
    hero: {
      eyebrow: "// AI 编程 Agent 工作台",
      h1a: "多个 AI 编程会话",
      accent: "在一个窗口里跑",
      lead: "一个桌面应用，默认以对话界面新建会话。深度接入 Claude Code、Codex、Kimi Code、Antigravity CLI、OpenCode、Grok 与 Qwen Code，另支持 36 款基础档 CLI。有会话等你批准时，灵动岛会提醒；不在电脑前，也可以在手机上处理。",
      github: "GitHub",
      note: "开源 · MIT · Windows 与 macOS · 无需预装 AI CLI",
      works: "核心深度接入",
    },
    day: {
      eyebrow: "一天里的 Meowo",
      title: "一个常见的工作日",
      lead: "图里是应用的真实界面，数据是演示用的。",
    },
    nodes: [
      {
        time: "09:00", tone: "run", eyes: { tone: "running", cue: "surprised" }, label: "开工",
        title: "开多个会话，按工作区分组",
        body: "默认在对话窗里选 Agent 和工作区（支持多个目录分组）就能开新会话，也可以由主会话拆出子任务并行推进。工具调用折叠成一行，终端弹出的菜单显示成按钮，草稿和截图批注自动保留。",
        demo: "chat",
      },
      {
        time: "10:30", tone: "warn", eyes: { tone: "pending" }, label: "待批准",
        title: "有会话要跑一条需要批准的命令",
        body: "灵动岛在屏幕顶部弹出提醒，点「打开」进入那个会话。审批卡上写着这条命令会动到什么，比如工作区外的路径、删除文件或联网。",
        demo: "island-alert",
      },
      {
        time: "12:30", tone: "run", eyes: { tone: "running", busy: true }, label: "离开工位",
        title: "在手机上处理审批",
        body: "在「设置 → 移动端」开启远程访问后扫码配对，支持局域网 / Tailscale 和 P2P 直连（可选自建中转服务器与分享链接）。需要通知时可在「设置 → 通知」开启 Bark 推送，点开即可批准命令、回答提问或发消息。",
        demo: "mobile",
      },
      {
        time: "14:00", tone: "done", eyes: { tone: "waiting" }, label: "回到电脑",
        title: "检查改动、编辑文件与 Git",
        body: "右侧面板的「更改」页签支持行内评论、查看提交历史与文件 blame，并在「分支」里新建、切换、合并清理分支；「文件」页签可直接编辑保存（Ctrl+S / ⌘S）。同一排还有终端和浏览器，Claude Code、Codex、Kimi、Antigravity CLI 和 OpenCode 均可操作面板浏览器。",
        demo: "panel",
      },
      {
        time: "17:30", tone: "err", eyes: { tone: "running", quota: 92 }, label: "额度见底",
        title: "额度快用完了",
        body: "灵动岛额度环显示 Claude Code、Codex、Kimi、Antigravity CLI（Windows）和 OpenCode（OpenCode Go）的额度，用到 85% 以上会变红。Claude Code、Codex、Kimi、OpenCode 与 Grok 支持多个官方账号，除 Qwen Code 外其余 6 家深度档均支持 API 中转。",
      },
      {
        time: "19:00", tone: "done", eyes: { tone: "running", cue: "star" }, label: "收工",
        title: "收尾与公共记忆",
        body: "跑完的会话头像在灵动岛亮起提示，标记完成后移入「已完成」。有价值的项目约定会沉淀到「设置 → 记忆」，可按工作区检索、批量确认或遗忘，下次对话也会标注引用了哪几条。",
      },
    ],
    agents: {
      eyebrow: "7 家深度档 + 36 款基础档",
      title: "支持多达 43 款 AI 编程 CLI",
      body: "核心 5 家（下图）之外，还深度接入了 Grok 与 Qwen Code（ACP 对话界面），以及 36 款基础档 CLI。没装的 CLI 可以在设置里安装和登录（Antigravity CLI 在 agy 内登录），hooks 自动配置。各家在额度、多账号、中转和浏览器工具上的差异见功能页对照表。",
      more: "查看完整能力对照",
    },
    trust: {
      eyebrow: "本地优先",
      title: "数据存在你自己的电脑上",
      cells: [
        { big: "0", title: "台自有服务器", body: "会话、设置和公共记忆只存在本机的 ~/.meowo/ 目录。例外是可选的「设置 → 通知」Bark 推送，以及你自行开启的 P2P 直连/中转服务。" },
        { big: "MIT", title: "开源", body: "源码和发版流程都在 GitHub 上。安装包由 GitHub Actions 从公开源码构建，应用内更新会校验 minisign 签名；想提前体验新功能可在「设置 → 关于 → 接收试用版」切换。" },
      ],
      releases: (count, since, prereleaseCount) => ({
        big: String(count),
        title: "个正式版本",
        body: `首个正式版发布于 ${since.slice(0, 4)} 年 ${Number(since.slice(5, 7))} 月${prereleaseCount > 0 ? `（另有 ${prereleaseCount} 个试用版）` : ""}，每个版本的改动都写在更新日志里。`,
      }),
    },
    platHead: { eyebrow: "平台", title: "Windows 与 macOS" },
    plats: [
      { title: "Windows", body: "灵动岛是屏幕顶部的一条胶囊，点开可以看会话和额度。位置可以左右拖动，也可以缩成一条细线。有全屏程序在前台时，它会自动隐藏。" },
      { title: "macOS", body: "有刘海的 Mac 上，灵动岛围在刘海周围。没有刘海时，它在菜单栏里，点图标弹出面板。菜单栏图标也是这双眼睛。" },
    ],
    more: "查看全部功能",
  },
  en: {
    hero: {
      eyebrow: "// AI coding agent workbench",
      h1a: "Run several AI coding sessions",
      accent: "in one window",
      lead: "A desktop app that opens new sessions in chat view by default. Deep integration for Claude Code, Codex, Kimi Code, Antigravity CLI, OpenCode, Grok and Qwen Code, plus 36 basic-tier CLIs. The island alerts you when a session waits, and you can handle approvals from your phone.",
      github: "GitHub",
      note: "Open source · MIT · Windows & macOS · no AI CLI needed upfront",
      works: "Core deep integrations",
    },
    day: {
      eyebrow: "A day with Meowo",
      title: "A typical workday",
      lead: "The screenshots are the real app with demo data.",
    },
    nodes: [
      {
        time: "09:00", tone: "run", eyes: { tone: "running", cue: "surprised" }, label: "Start",
        title: "Start several sessions in workspaces",
        body: "Pick an agent and a multi-folder workspace to start in chat view by default, or let a main session dispatch subtasks in parallel. Tool calls fold into one line, terminal menus show up as buttons, and drafts with annotated images save automatically.",
        demo: "chat",
      },
      {
        time: "10:30", tone: "warn", eyes: { tone: "pending" }, label: "Pending approval",
        title: "A session wants to run a command that needs approval",
        body: "The island shows an alert at the top of the screen. Click Open to go to that session. The approval card lists what the command will touch, such as paths outside the workspace, deleted files or network access.",
        demo: "island-alert",
      },
      {
        time: "12:30", tone: "run", eyes: { tone: "running", busy: true }, label: "Away from the desk",
        title: "Handle the approval on your phone",
        body: "Turn on remote access under Settings → Mobile and pair once with a QR code, over LAN / Tailscale or P2P direct connection (with optional self-hosted relay and share link). Enable Bark push under Settings → Notifications to jump straight into the session.",
        demo: "mobile",
      },
      {
        time: "14:00", tone: "done", eyes: { tone: "waiting" }, label: "Back at the desk",
        title: "Review changes, edit files & Git",
        body: "The Changes tab supports line comments, commit history, file blame, and branch create/switch/cleanup. The Files tab lets you edit and save in place (Ctrl+S / ⌘S). Terminal and Browser sit in the same row; Claude Code, Codex, Kimi, Antigravity CLI and OpenCode can all drive the panel browser.",
        demo: "panel",
      },
      {
        time: "17:30", tone: "err", eyes: { tone: "running", quota: 92 }, label: "Quota running low",
        title: "Quota is almost used up",
        body: "The quota ring tracks Claude Code, Codex, Kimi, Antigravity CLI (Windows) and OpenCode (OpenCode Go), turning red past 85%. Claude Code, Codex, Kimi, OpenCode and Grok support multiple official accounts, and all deep-tier agents except Qwen Code support API relay.",
      },
      {
        time: "19:00", tone: "done", eyes: { tone: "running", cue: "star" }, label: "Wrap up",
        title: "Wrap up & shared memory",
        body: "Finished sessions show a dot on the island and move to Done once reviewed. Project conventions can live in Settings → Memory, where you can search by workspace, batch-confirm or forget items, and see which memories each chat referenced.",
      },
    ],
    agents: {
      eyebrow: "7 deep-tier + 36 basic-tier",
      title: "Works with 43 AI coding CLIs",
      body: "Alongside the five shown here, Meowo adds deep ACP chat integration for Grok and Qwen Code plus 36 basic-tier CLIs. Install and sign in from Settings (Antigravity CLI signs in inside agy); hooks are wired automatically. See the full matrix on the features page for quota, account, relay and browser differences.",
      more: "Compare all agents",
    },
    trust: {
      eyebrow: "Local-first",
      title: "Your data stays on your computer",
      cells: [
        { big: "0", title: "servers of our own", body: "Sessions, settings and shared memory stay under ~/.meowo/ on your machine. Exceptions are optional Bark push under Settings → Notifications and any P2P/relay service you enable." },
        { big: "MIT", title: "Open source", body: "Source and release builds live on GitHub Actions, and in-app updates verify a minisign signature. Opt into previews under Settings → About → Get beta versions." },
      ],
      releases: (count, since, prereleaseCount) => ({
        big: String(count),
        title: "stable releases",
        body: `First stable release in ${new Date(`${since}-01T00:00:00Z`).toLocaleString("en-US", { month: "long", year: "numeric", timeZone: "UTC" })}${prereleaseCount > 0 ? ` (${prereleaseCount} pre-releases separately)` : ""}. Every version is documented in the changelog.`,
      }),
    },
    platHead: { eyebrow: "Platforms", title: "Windows and macOS" },
    plats: [
      { title: "Windows", body: "The island is a pill at the top of the screen. Click it to see sessions and quota. You can drag it left or right, or shrink it to a thin strip. It hides while a full-screen app is in front." },
      { title: "macOS", body: "On a Mac with a notch, the island sits around the notch. Without a notch, it lives in the menu bar and opens a panel when you click the icon. The menu-bar icon shows the same eyes." },
    ],
    more: "See all features",
  },
};

function NodeDemo({ demo, lang }: { demo: Demo; lang: Lang }) {
  if (demo === "mobile") {
    return (
      <div className="tl-demo tl-demo-phone">
        {/* 手机远程页的真实布局（app/src/demo/mobileEmbed.tsx） */}
        <div className="phone-shell">
          <DemoFrame lang={lang} page="mobile" />
        </div>
      </div>
    );
  }
  if (demo === "chat") {
    return (
      <div className="tl-demo tl-demo-chat">
        {/* 真实 ChatWindow + 假会话（app/src/demo/chatEmbed.tsx） */}
        <DemoFrame lang={lang} page="chat" />
      </div>
    );
  }
  return (
    <div className="tl-demo">
      {demo === "panel" ? (
        // 真实 ChatWindow，右侧面板开着更改页签（app/src/demo/panelEmbed.tsx）
        <DemoFrame lang={lang} page="panel" />
      ) : (
        // 真实灵动岛组件，定格在审批提醒那一刻（IslandStage scene="alert"）
        <DemoFrame lang={lang} page="island" scene="alert" />
      )}
    </div>
  );
}

export default async function HomeContent({ lang }: { lang: Lang }) {
  const [release, stats] = await Promise.all([getLatestRelease(), getReleaseStats()]);
  const c = CONTENT[lang];
  const trustCells = stats
    ? [...c.trust.cells, c.trust.releases(stats.count, stats.since, stats.prereleaseCount)]
    : c.trust.cells;

  return (
    <main>
      {/* Hero：吉祥物眼睛（跟着鼠标看）+ 主张 + 双 CTA + 支持的五家 + 灵动岛演示 */}
      <section className="hero">
        <div className="container">
          <div className="hero-eyes">
            <Mascot tone="running" size={132} />
          </div>
          <span className="eyebrow">{c.hero.eyebrow}</span>
          <h1 className="h-display">
            {c.hero.h1a}
            <br />
            <span className="acc">{c.hero.accent}</span>
          </h1>
          <p className="lead">{c.hero.lead}</p>
          <div className="hero-cta">
            <DownloadButton
              lang={lang}
              version={release?.tag}
              windows={release?.windows ?? null}
              macosArm={release?.macosArm ?? null}
              macosIntel={release?.macosIntel ?? null}
              fallbackHref={withLang(lang, "/download")}
              className="btn btn-primary btn-lg"
            />
            <a className="btn btn-ghost btn-lg" href={REPO} target="_blank" rel="noopener noreferrer">
              <GitHubIcon />
              {c.hero.github}
            </a>
          </div>
          <p className="hero-note">
            {c.hero.note}
            {release ? ` · ${release.tag}` : ""}
          </p>
          <div className="hero-agents" aria-label={c.hero.works}>
            <span className="hero-agents-label">{c.hero.works}</span>
            {AGENTS.map((a) => (
              <span key={a.id} className="hero-agent">
                <AgentLogo id={a.id} size={22} />
                {a.name}
              </span>
            ))}
          </div>
          <div className="hero-stage">
            <div className="stage">
              {/* 灵动岛演示：首屏主演示 eager 加载避免白屏（app/src/demo/IslandStage.tsx） */}
              <DemoFrame lang={lang} eager />
            </div>
          </div>
        </div>
      </section>

      {/* 一天的时间线：左边时间 + 那一刻的眼睛表情，右边说明 + 真实界面 */}
      <section className="section">
        <div className="container">
          <div className="section-head">
            <span className="eyebrow">{c.day.eyebrow}</span>
            <h2 className="h1">{c.day.title}</h2>
            <p className="lead">{c.day.lead}</p>
          </div>
          <ol className="tl">
            {c.nodes.map((n) => (
              <li key={n.time} className="tl-node" data-tone={n.tone}>
                <div className="tl-rail">
                  <time className="tl-time">{n.time}</time>
                  <span className="tl-eyes">
                    <Mascot tone={n.eyes.tone} cue={n.eyes.cue} quota={n.eyes.quota} busy={n.eyes.busy} size={64} />
                  </span>
                </div>
                <div className="tl-body">
                  <span className="tl-label">{n.label}</span>
                  <h3 className="tl-title">{n.title}</h3>
                  <p className="tl-text">{n.body}</p>
                  {n.demo && (
                    <Reveal>
                      <NodeDemo demo={n.demo} lang={lang} />
                    </Reveal>
                  )}
                </div>
              </li>
            ))}
          </ol>
        </div>
      </section>

      {/* 五家 Agent */}
      <section className="section section-sunken">
        <div className="container">
          <div className="agents-band">
            <div>
              <span className="eyebrow">{c.agents.eyebrow}</span>
              <h2 className="h1">{c.agents.title}</h2>
              <p className="lead">{c.agents.body}</p>
              <Link className="btn btn-ghost agents-more" href={`${withLang(lang, "/features")}#agents`}>
                {c.agents.more} <ArrowRightIcon />
              </Link>
            </div>
            <ul className="agents-list">
              {AGENTS.map((a) => (
                <li key={a.id}>
                  <AgentLogo id={a.id} size={36} />
                  <span>{a.name}</span>
                </li>
              ))}
            </ul>
          </div>
        </div>
      </section>

      {/* 本地优先 / 可信 */}
      <section className="section">
        <div className="container">
          <div className="section-head">
            <span className="eyebrow">{c.trust.eyebrow}</span>
            <h2 className="h1">{c.trust.title}</h2>
          </div>
          <div className="trust">
            {trustCells.map((t) => (
              <Reveal key={t.title}>
                <div className="trust-cell">
                  <div className="trust-big">{t.big}</div>
                  <div className="trust-title">{t.title}</div>
                  <p>{t.body}</p>
                </div>
              </Reveal>
            ))}
          </div>
        </div>
      </section>

      {/* 平台 */}
      <section className="section section-sunken">
        <div className="container">
          <div className="section-head">
            <span className="eyebrow">{c.platHead.eyebrow}</span>
            <h2 className="h1">{c.platHead.title}</h2>
          </div>
          <div className="grid grid-2">
            {c.plats.map((pl) => (
              <Reveal key={pl.title}>
                <div className="fcard plat-card">
                  <h3>{pl.title}</h3>
                  <p>{pl.body}</p>
                </div>
              </Reveal>
            ))}
          </div>
          <div className="center-cta">
            <Link className="btn btn-ghost" href={withLang(lang, "/features")}>
              {c.more} <ArrowRightIcon />
            </Link>
          </div>
        </div>
      </section>

      <CtaBand lang={lang} />
    </main>
  );
}
