import type { ReactNode } from "react";
import Link from "next/link";
import { PlusIcon } from "@/components/icons";
import CtaBand from "@/components/CtaBand";
import { withLang, type Lang } from "@/lib/i18n";
import { REPO } from "@/lib/site";

type QA = { q: string; a: ReactNode };

function build(lang: Lang): { head: { eyebrow: string; title: string; lead: string }; qa: QA[]; ctaTitle: string; ctaSub: string } {
  const docs = withLang(lang, "/docs");
  if (lang === "en") {
    return {
      head: { eyebrow: "FAQ", title: "Frequently asked questions", lead: "About supported tools, phone access & P2P, privacy, accounts and proxies, and platform support." },
      ctaTitle: "Still have questions?",
      ctaSub: "Open an Issue or Discussion on GitHub.",
      qa: [
        { q: "Which AI coding CLIs does Meowo support?", a: "Seven deep-tier agents are integrated (Claude Code, Codex, Kimi Code, Antigravity CLI, OpenCode, Grok and Qwen Code), plus 36 basic-tier CLIs (such as GitHub Copilot, Cursor, Aider, Goose, Cline and Continue) hosted in managed terminals." },
        { q: "How is this different from just using the terminal?", a: "With plain terminals you switch between windows and check each one yourself. In Meowo, new sessions open in the chat window by default, approvals show up as cards, workspaces group multiple folders, and the island alerts you when a session waits. Every session still runs in a real terminal or structured chat protocol, and you can switch to the terminal view anytime." },
        { q: "Is my session data uploaded to the cloud?", a: (<>No. Sessions, settings and shared memory are written only to <code className="inline">~/.meowo/</code> on your machine. Meowo has no server of its own. The only exceptions are optional features you turn on yourself: Bark push under <strong>Settings → Notifications</strong> (sends push text through Bark&apos;s server) and any P2P direct / TURN relay service you enable.</>) },
        { q: "Do I need to configure hooks manually?", a: (<>Usually not. On startup Meowo wires the reporter into the AI coding CLIs it detects, backing up first so your existing config isn&apos;t broken. For troubleshooting or manual setup, see the <Link href={docs}>docs</Link>.</>) },
        { q: "Where do sessions open by default?", a: (<>New sessions open in the <strong>chat window</strong> by default, while opening existing cards from the board/list can be set to the chat window or an external terminal under Settings (Windows Terminal, WezTerm, PowerShell, Command Prompt; Terminal, iTerm2, Ghostty on macOS). Sessions started in your own standalone terminal are hidden by default: turn them on under <strong>Settings → Sessions → Show external sessions</strong>.</>) },
        { q: "What can I do from my phone?", a: "Most of what you do in the chat window: read and reply, handle approvals and questions, switch agent/account/model, create workspaces, start or fork sessions, view the terminal, Changes and localhost phone preview, toggle keep-awake/push, and export chats." },
        { q: "Does phone access need a public IP? Is it safe?", a: (<>No public IP needed. Under <strong>Settings → Mobile</strong> you get two paths: (1) <strong>LAN / Tailscale</strong> (plain HTTP protected by an access token; bind to Tailscale only under <strong>Advanced › Bind interface</strong> on untrusted Wi-Fi), and (2) <strong>P2P direct connection</strong> (encrypted channel, with optional self-hosted TURN relay and share link under <strong>Advanced</strong>). Bark push is configured separately under <strong>Settings → Notifications</strong>. See the <Link href={`${docs}#remote`}>mobile guide</Link>.</>) },
        { q: "Can the agent use the browser in the side panel? Can I stop it?", a: "Yes. Claude Code, Codex, Kimi, Antigravity CLI and OpenCode sessions can open pages, click, type, read content and take screenshots in the panel browser. Click Take over anytime to pause it. Turning the feature off in Settings blocks running sessions immediately on their next call." },
        { q: "Can I see the agent's task progress and subtasks?", a: "Yes. The progress panel lists todos, subtasks dispatched by the main session and background commands, and refreshes live. While a background command runs, the session isn't marked as waiting for input." },
        { q: "What proxy formats are supported, and where do they apply?", a: (<>Set a global default rule, or override per agent. Supports HTTP, URLs with username and password, and <code className="inline">host:port:user:pass</code>; only Kimi and Antigravity CLI accept SOCKS. The config applies to Meowo&apos;s usage queries, CLI installs and launched sessions (only Claude Code also applies it to your own standalone terminal sessions).</>) },
        { q: "Can I keep multiple accounts for one tool?", a: "Yes, for Claude Code, Codex, Kimi, OpenCode and Grok (Qwen Code has no account integration yet; Antigravity CLI keeps one official login). For Claude Code, Codex and Kimi, running sessions can follow the switch. Grok isolates accounts via GROK_HOME without migrating sessions across accounts." },
        { q: "No official account? Can I use an API relay?", a: "Yes, for six deep-tier agents: Claude Code, Codex, Kimi (modern CLI), Antigravity CLI, OpenCode and Grok (not Qwen Code yet). Fill in the relay address, model name and key. Official login and relay are mutually exclusive, and official quota doesn't apply while using a relay (Antigravity CLI shares conversations between official login and relay)." },
        { q: "Windows says “Windows protected your PC”. Is that OK?", a: (<>The Windows installer isn&apos;t code-signed yet, so SmartScreen shows this on first run. Choose “More info” → “Run anyway”. You can also install via <code className="inline">winget install --id larrygogo.Meowo --exact</code>. Builds come from GitHub Actions using public source, in-app updates verify a minisign signature, and macOS builds are signed and notarized.</>) },
        { q: "Can I change how it looks or try beta builds?", a: "Yes. Choose dark, light or follow the system, adjust UI scale and chat width, or hide the island under Settings → Appearance. Finished turns fold automatically to keep the final answer readable. To try new builds early, toggle Settings → About → Get beta versions." },
        { q: "Does it support Linux?", a: "Only Windows and macOS installers are provided for now. Linux packaging is planned but not done yet. Track progress in GitHub Releases." },
        { q: "Does it use a lot of resources?", a: "No. The reporter only starts when a hook fires, writes the database and exits. The Meowo app itself stays resident and refreshes by watching local file changes, at very low cost." },
        { q: "Is it free? Can I use it commercially?", a: (<>Free, open source, MIT-licensed: use and modify it freely. Source on <a href={REPO} target="_blank" rel="noopener noreferrer">GitHub</a>.</>) },
        { q: "How do I uninstall, and what's left behind?", a: (<>Uninstall the app the usual way for your OS. Session data and settings live in <code className="inline">~/.meowo/</code>. To fully clean up, also remove entries whose command contains <code className="inline">meowo-reporter</code> from each AI CLI&apos;s hook config; don&apos;t delete your other custom hooks.</>) },
      ],
    };
  }
  return {
    head: { eyebrow: "FAQ", title: "常见问题", lead: "关于支持范围、移动端与 P2P 直连、隐私、账号与网络代理，以及平台兼容。" },
    ctaTitle: "还有问题？",
    ctaSub: "可以在 GitHub 上开 Issue 或 Discussion。",
    qa: [
      { q: "Meowo 支持哪些 AI 编程 CLI？", a: "深度接入了 7 家（Claude Code、Codex、Kimi Code、Antigravity CLI、OpenCode、Grok 和 Qwen Code），另有 36 款基础档 CLI（如 GitHub Copilot、Cursor、Aider、Goose、Cline、Continue 等），可在托管终端中统一管理。" },
      { q: "这和直接用终端有什么区别？", a: "只用终端时，要自己在几个窗口之间切换查看。在 Meowo 里，新建会话默认在对话窗里打开，多目录可归入工作区，待批准命令显示成卡片，灵动岛会在会话等待时提醒。底层仍运行在真实终端或结构化协议里，随时可切回终端视图。" },
      { q: "我的会话数据会上传到云端吗？", a: (<>不会。会话、设置和公共记忆只存在本机的 <code className="inline">~/.meowo/</code> 目录，Meowo 没有自有服务器。例外仅限你主动开启的可选功能：「<strong>设置 → 通知</strong>」里的 Bark 推送（推送内容经 Bark 服务器转发），以及你自行启用的 P2P 直连 / TURN 中转服务。</>) },
      { q: "需要手动配置 hooks 吗？", a: (<>一般不需要。Meowo 启动时会为检测到的 AI 编程 CLI 接入 reporter，写之前先备份，不会破坏已有配置。需要排查或手动接入时见<Link href={docs}>文档</Link>。</>) },
      { q: "会话默认在哪里打开？外部终端的会话呢？", a: (<>新建会话默认打开<strong>对话窗口</strong>；点击已有卡片时可在设置里选择对话窗或外部终端（Windows Terminal、WezTerm、PowerShell、命令提示符；macOS 上为 Terminal、iTerm2、Ghostty）。你在自己终端里启动的外部会话<strong>默认隐藏</strong>，可在「<strong>设置 → 会话 → 显示外部会话</strong>」打开。</>) },
      { q: "手机上能做哪些事？", a: "对话窗里的大部分操作都能在手机浏览器完成：查看和回复对话、处理审批和提问、切换 Agent / 账号 / 模型、新建工作区、新建或分叉会话、查看终端画面 / 改动 / localhost 手机预览、开关防休眠与推送、导出对话。" },
      { q: "手机远程需要公网 IP 吗？安全吗？", a: (<>不需要公网 IP。在「<strong>设置 → 移动端</strong>」提供两条路径：（1）<strong>局域网 / Tailscale</strong>（明文 HTTP + 令牌鉴权，不可信网络建议在「<strong>高级 › 绑定网卡</strong>」选仅 Tailscale）；（2）<strong>P2P 直连</strong>（建立加密通道，可在「<strong>高级</strong>」填写自建 TURN 中转与复制分享链接）。Bark 推送已迁至「<strong>设置 → 通知</strong>」。详情见<Link href={`${docs}#remote`}>移动端文档</Link>。</>) },
      { q: "Agent 能操作右侧面板的浏览器吗？能叫停吗？", a: "能。Claude Code、Codex、Kimi、Antigravity CLI 和 OpenCode 会话均支持在面板浏览器里打开网页、点击、输入、读取内容和截图。随时可点「接管」叫停；在设置里关闭后，运行中的会话在下次调用工具时会立即被拦截。" },
      { q: "能看到 Agent 的任务进度和子任务吗？", a: "能。进度面板列出待办清单、主会话派出的子任务以及仍在后台运行的命令，实时刷新；后台命令未结束时，会话不会被标成等待输入。" },
      { q: "网络代理支持哪些格式，在哪里生效？", a: (<>可以设置全局默认规则，也可以按 Agent 单独设置。支持 HTTP、带用户名密码的 URL，以及 <code className="inline">host:port:user:pass</code>；SOCKS 仅 Kimi 和 Antigravity CLI 支持。配置用于用量查询、CLI 安装和从 Meowo 启动的会话（其中仅 Claude Code 也会对你自己在终端里开的会话生效）。</>) },
      { q: "同一个工具能挂多个账号吗？", a: "Claude Code、Codex、Kimi、OpenCode 和 Grok 支持多个官方账号（Qwen Code 暂未接入账号，Antigravity CLI 仅单一官方账号）。切换时，Claude Code、Codex 和 Kimi 可让运行中的会话一起切换；Grok 通过 GROK_HOME 隔离账号，跨账号不迁移会话。" },
      { q: "没有官方账号，能用 API 中转吗？", a: "可以。6 家深度档支持 API 中转：Claude Code、Codex、Kimi（新版 CLI）、Antigravity CLI、OpenCode 与 Grok（Qwen Code 暂不支持）。填入中转地址、模型名和密钥即可启用；官方账号与中转互斥，中转下官方额度不适用（Antigravity CLI 官方与中转共享对话历史）。" },
      { q: "Windows 提示「Windows 已保护你的电脑」，正常吗？", a: (<>正常。Windows 安装包暂时没有代码签名，首次运行时 SmartScreen 会拦截，点「更多信息」→「仍要运行」即可。也可用 <code className="inline">winget install --id larrygogo.Meowo --exact</code> 安装。安装包由 GitHub Actions 从公开源码构建，应用内自动更新校验 minisign 签名；macOS 安装包已签名公证。</>) },
      { q: "外观能改吗？能提前体验试用版吗？", a: "能。可选择深色、浅色或跟随系统，调整界面缩放和对话内容宽度，也可在「设置 → 外观」隐藏灵动岛。回合结束后会自动折叠过程消息，只显示最终回答。想提前试用新功能，在「设置 → 关于 → 接收试用版」打开即可。" },
      { q: "支持 Linux 吗？", a: "目前只提供 Windows 和 macOS 的安装包。Linux 打包在计划里，还没做。进展看 GitHub Releases。" },
      { q: "会一直占用系统资源吗？", a: "不会。reporter 只在触发 hook 时启动，写完数据库就退出。常驻的只有 Meowo 应用本身，它靠监听本地文件变化来刷新，开销很小。" },
      { q: "免费吗？可以商用吗？", a: (<>免费，开源，MIT 许可证，可以自由使用和修改。源码见 <a href={REPO} target="_blank" rel="noopener noreferrer">GitHub</a>。</>) },
      { q: "如何卸载？会残留什么？", a: (<>按系统常规方式卸载应用。会话数据和应用设置位于 <code className="inline">~/.meowo/</code>。如需彻底清理，再从各 AI CLI 的 hook 配置中删除命令包含 <code className="inline">meowo-reporter</code> 的条目；不要删除其他自定义 hooks。</>) },
    ],
  };
}

export default function FaqContent({ lang }: { lang: Lang }) {
  const { head, qa, ctaTitle, ctaSub } = build(lang);
  return (
    <main>
      <section className="pagehead">
        <div className="container">
          <span className="eyebrow">{head.eyebrow}</span>
          <h1 className="h1">{head.title}</h1>
          <p className="lead">{head.lead}</p>
        </div>
      </section>

      <section className="section-sm">
        <div className="container">
          <div className="faq">
            {qa.map((item, i) => (
              <details key={item.q} open={i === 0}>
                <summary>
                  {item.q}
                  <span className="chev">
                    <PlusIcon />
                  </span>
                </summary>
                <div className="faq-a">{item.a}</div>
              </details>
            ))}
          </div>
        </div>
      </section>

      <CtaBand lang={lang} title={ctaTitle} subtitle={ctaSub} />
    </main>
  );
}
