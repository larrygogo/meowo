import { DOCS_CLAUDE_CODE } from "@/lib/site";
import { InfoIcon, PlusIcon } from "@/components/icons";
import { type Lang } from "@/lib/i18n";

const TOC = {
  zh: [
    { id: "how", label: "工作原理" },
    { id: "connect", label: "自动接入" },
    { id: "manual", label: "手动接入 Claude Code" },
    { id: "troubleshoot", label: "首次打开排查" },
    { id: "external", label: "外部会话" },
    { id: "browser", label: "浏览器工具" },
    { id: "remote", label: "移动端与 P2P 直连" },
    { id: "data", label: "数据与配置" },
  ],
  en: [
    { id: "how", label: "How it works" },
    { id: "connect", label: "Auto-connect" },
    { id: "manual", label: "Manual Claude Code setup" },
    { id: "troubleshoot", label: "First-launch troubleshooting" },
    { id: "external", label: "External sessions" },
    { id: "browser", label: "Browser tools" },
    { id: "remote", label: "Mobile & P2P direct" },
    { id: "data", label: "Data & config" },
  ],
};

const HEAD = {
  zh: { eyebrow: "文档", title: "文档", lead: "工作原理、接入与排查、外部会话、浏览器工具、移动端与 P2P 直连，以及数据和配置文件的位置。", toc: "目录" },
  en: { eyebrow: "Docs", title: "Docs", lead: "How it works, hook setup and troubleshooting, external sessions, browser tools, mobile & P2P access, and where data lives.", toc: "Contents" },
};

const FLOW = ` Claude Code 会话
   │  触发 hooks（SessionStart / UserPromptSubmit / PostToolUse / Stop …）
   │  渲染 statusline（取得准确的 Context 百分比）
   ▼
 meowo-reporter（命令行，读 stdin 的事件 JSON）
   │  解析事件、标题、项目、todo、Context 用量
   ▼
 ~/.meowo/board.db（SQLite，WAL）
   ▲
   │  文件监听 + 去抖刷新
 meowo-app（Tauri 桌面应用，React 前端）`;

const FLOW_EN = ` Claude Code session
   │  fires hooks (SessionStart / UserPromptSubmit / PostToolUse / Stop …)
   │  renders the statusline (for an accurate Context %)
   ▼
 meowo-reporter (CLI, reads event JSON from stdin)
   │  parses events, title, project, todos, Context usage
   ▼
 ~/.meowo/board.db (SQLite, WAL)
   ▲
   │  file watch + debounced refresh
 meowo-app (Tauri desktop app, React front end)`;

function EnDocs() {
  return (
    <article className="prose">
      <h2 id="how">How it works</h2>
      <p>Using Claude Code as the example; Codex / Kimi / Antigravity CLI / Qwen Code use their own CLI hook mechanisms (OpenCode uses a bridge plugin; Grok relies on CLI self-reporting and ACP), and the data all lands in the same local database.</p>
      <div className="codeblock"><pre>{FLOW_EN}</pre></div>
      <ul>
        <li><strong>meowo-reporter</strong> is a one-shot process with no state. It starts on each hook, reads the event, writes the DB, and exits, so it never blocks the session.</li>
        <li><strong>meowo-app</strong> watches <code className="inline">~/.meowo/</code> on startup and refreshes the UI whenever the DB changes. It also runs background tasks such as marking idle sessions and importing history on first launch.</li>
        <li>The two sides talk only through this SQLite file and don&rsquo;t depend on each other at runtime.</li>
        <li>Sessions started from Meowo open in the chat window by default and run in a terminal (PTY) hosted by <strong>meowo-app</strong> (or via the CLI&rsquo;s structured chat/ACP protocol).</li>
        <li>With phone access on, <strong>meowo-app</strong> runs a small HTTP server allowing only a whitelist of calls; optional P2P direct connection establishes an encrypted channel to the phone browser.</li>
      </ul>

      <h2 id="connect">Auto-connect AI coding CLIs</h2>
      <p>Meowo receives session events through each AI coding CLI&rsquo;s hooks. On startup it detects the tools on your machine and idempotently wires <code className="inline">meowo-reporter</code> into their config.</p>
      <div className="callout">
        <span className="ci"><InfoIcon /></span>
        <span><strong>With the installer you usually don&rsquo;t need to do anything manually.</strong> Meowo backs up config before writing, keeps your existing hooks, and won&rsquo;t re-edit when things are already correct. For Claude Code it fills in the required hook events in <code className="inline">~/.claude/settings.json</code> and wraps the statusLine into <code className="inline">~/.meowo/statusline.sh</code> for an accurate Context %. Writes are atomic; the CLI must have run or logged in once to create its config directory.</span>
      </div>
      <p>Once connected, new sessions show up in the window automatically. For Claude Code itself, see the <a href={DOCS_CLAUDE_CODE} target="_blank" rel="noopener noreferrer">official docs</a>.</p>

      <h2 id="manual">Manual Claude Code setup (optional)</h2>
      <p>If you don&rsquo;t want to launch the app first, or need to write to a custom settings path, you can hook it up by hand:</p>
      <div className="codeblock"><pre>{`# Run from the repo root.
# 1. Build meowo-reporter (the Rust workspace root is app/src-tauri)
(cd app/src-tauri && cargo build --release -p meowo-reporter)

# 2. Wire into ~/.claude/settings.json hooks (use an absolute path)
# Windows:
bun scripts/install-hooks.mjs "<repo-abs-path>/app/src-tauri/target/release/meowo-reporter.exe"
# macOS / Linux:
bun scripts/install-hooks.mjs "<repo-abs-path>/app/src-tauri/target/release/meowo-reporter"`}</pre></div>
      <p>The script attaches the reporter to the hook events it needs (SessionStart / UserPromptSubmit / PostToolUse / Stop / SessionEnd / PermissionRequest, plus PreToolUse&rsquo;s AskUserQuestion / ExitPlanMode; normal hooks get a 5s timeout, PermissionRequest 310s so it can wait for your approval). Running it again with the same path won&rsquo;t duplicate entries or break your existing hooks.</p>
      <div className="callout">
        <span className="ci"><InfoIcon /></span>
        <span>This script only handles Claude Code. codex, kimi, antigravity, and qwen-code connect through their own native hook config (with <code className="inline">--provider ...</code>); opencode generates a bridge plugin under <code className="inline">~/.config/opencode/plugin/</code> instead; grok is hookless. None of them go through this script.</span>
      </div>

      <h2 id="troubleshoot">First-launch troubleshooting</h2>
      <ul>
        <li><strong>Windows SmartScreen prompt</strong>: Windows installers are not code-signed yet. Click “More info” → “Run anyway”. In-app updates check a minisign signature separately.</li>
        <li><strong>CLI not installed or not signed in</strong>: Install the CLI under <strong>Settings → Agents</strong>. Antigravity CLI must sign in inside <code className="inline">agy</code> itself; the other deep-tier CLIs (except Qwen Code) can sign in from Meowo.</li>
        <li><strong>Missing hooks or session status stuck</strong>: If a CLI was updated or its config was overwritten, open <strong>Settings → Agents</strong> and use the repair action to re-wire hooks idempotently.</li>
        <li><strong>macOS Automation prompt</strong>: The first time a session opens in Terminal or iTerm2, macOS asks for Automation permission. Allow it so Meowo can drive the tab.</li>
      </ul>

      <h2 id="external">External sessions</h2>
      <p>Sessions started outside Meowo (for example in your own standalone terminal) are <strong>hidden by default</strong> to keep the sidebar focused.</p>
      <p>To show them alongside Meowo-managed sessions, turn on <strong>Settings → Sessions → Show external sessions</strong>. Once enabled, their folders appear in the session list as well. Notifications for external sessions have a separate toggle under <strong>Settings → Notifications</strong> and are also off by default.</p>

      <h2 id="browser">Browser tools</h2>
      <p><strong>Claude Code, Codex, Kimi, Antigravity CLI and OpenCode</strong> sessions can operate the built-in browser tab in the right panel: open pages, click, type, read content and take screenshots. <code className="inline">localhost</code> links in chat open straight inside this panel.</p>
      <ul>
        <li>While an agent controls the page, you see an active cursor/indicator and your clicks are paused. Click <strong>Take over</strong> anytime to stop the agent and interact yourself.</li>
        <li>The browser agent toggle is on by default in Settings. Turning it off blocks running sessions immediately on the next tool call.</li>
      </ul>

      <h2 id="remote">Mobile & P2P direct</h2>
      <p>Open <strong>Settings → Mobile</strong> to enable remote access and pair your phone&rsquo;s browser via QR code (no app install required). There are two ways to connect:</p>

      <h3>Path 1: LAN / Tailscale (Advanced › Bind interface)</h3>
      <ol>
        <li>Toggle on <strong>Enable remote access</strong> in <strong>Settings → Mobile</strong> (default port <code className="inline">18620</code>).</li>
        <li>Under <strong>Advanced › Bind interface</strong>, choose <strong>Tailscale only (recommended)</strong> so your phone connects from anywhere over Tailscale, or <strong>All interfaces</strong> for same Wi-Fi LAN use.</li>
        <li>Scan the QR code or copy the address into your phone browser. Regenerating the access token unpairs all existing phones.</li>
      </ol>

      <h3>Path 2: P2P direct / self-hosted relay (Advanced › P2P connection)</h3>
      <ol>
        <li>Under <strong>Settings → Mobile → Advanced</strong>, enable <strong>P2P connection</strong> (defaults to the built-in signaling URL, or enter your own HTTPS connection service URL).</li>
        <li>Optional: add a self-hosted TURN relay (<code className="inline">turn://secret@host:port</code>) for strict NATs where direct hole-punching fails, and use <strong>Copy share link</strong> to share the relay configuration.</li>
        <li>Wait until status shows <strong>Connected</strong>, then scan the P2P QR code in <strong>Settings → Mobile</strong> or paste the pairing link in Safari/Chrome.</li>
      </ol>

      <h3>Bark push notifications</h3>
      <p>Configure <a href="https://github.com/Finb/Bark" target="_blank" rel="noopener noreferrer">Bark</a> (<code className="inline">https://api.day.app/&lt;your key&gt;</code>; iPhone app) under <strong>Settings → Notifications</strong> (not Mobile), and tap “Send a test” to verify.</p>

      <div className="callout">
        <span className="ci"><InfoIcon /></span>
        <span>Path 1 (LAN / Tailscale) uses plain HTTP and can be sniffed on untrusted Wi-Fi; prefer Tailscale only. Regenerating the token unpairs every phone. Bark pushes (session title, agent&rsquo;s last message, session link) pass through Bark&rsquo;s server.</span>
      </div>

      <h2 id="data">Data & config</h2>
      <ul>
        <li><strong>Database</strong>: <code className="inline">~/.meowo/board.db</code> (SQLite, WAL). Override the path with <code className="inline">MEOWO_DB</code>.</li>
        <li><strong>App settings</strong>: <code className="inline">~/.meowo/settings.json</code>. Notifications, theme, UI scale, island, mobile access, external session toggles and update channel live here.</li>
        <li><strong>Diagnostic log</strong>: <code className="inline">~/.meowo/logs/meowo.log</code> (installed builds). Export it from Settings and attach it when reporting a problem.</li>
        <li><strong>Usage cache</strong>: <code className="inline">~/.meowo/usage-cache.json</code>.</li>
        <li><strong>statusLine wrapper</strong>: <code className="inline">~/.meowo/statusline.sh</code>. Generated and maintained by the app; no need to edit.</li>
        <li><strong>First-import marker</strong>: <code className="inline">~/.meowo/imported.json</code>. Delete it to re-import recent history on the next launch.</li>
      </ul>
    </article>
  );
}

function ZhDocs() {
  return (
    <article className="prose">
      <h2 id="how">工作原理</h2>
      <p>以 Claude Code 为例；Codex / Kimi / Antigravity CLI / Qwen Code 走各自 CLI 的 hook 机制（OpenCode 走桥接插件，Grok 靠 CLI 自报与 ACP），数据最终都落到同一份本地数据库。</p>
      <div className="codeblock"><pre>{FLOW}</pre></div>
      <ul>
        <li><strong>meowo-reporter</strong> 是一次性进程，不保存状态。每次触发 hook 时启动，读取事件、写库，然后退出，不会阻塞会话。</li>
        <li><strong>meowo-app</strong> 启动时监听 <code className="inline">~/.meowo/</code> 目录的变化，库一变就刷新界面，并负责标记空闲会话和首次启动导入历史会话。</li>
        <li>两端只通过这个 SQLite 文件通信，运行时不互相依赖。</li>
        <li>从 Meowo 新建的会话默认以对话界面打开，底层跑在 <strong>meowo-app</strong> 托管的终端（PTY）或 CLI 的结构化对话 / ACP 协议里。</li>
        <li>开启移动端远程后，<strong>meowo-app</strong> 会运行一个只放行白名单接口的小 HTTP 服务；开启 P2P 直连时则会与手机浏览器建立加密通道。</li>
      </ul>

      <h2 id="connect">自动接入 AI 编程 CLI</h2>
      <p>Meowo 通过各个 AI 编程 CLI 的 hooks 接收会话事件。应用启动时会检测本机已有的工具，并将 <code className="inline">meowo-reporter</code> 幂等接入对应配置。</p>
      <div className="callout">
        <span className="ci"><InfoIcon /></span>
        <span><strong>用安装包时一般不需要手动操作。</strong> Meowo 写入前会备份配置，保留已有 hooks，配置已经正确时不会重复修改。以 Claude Code 为例，它会补齐 <code className="inline">~/.claude/settings.json</code> 中所需的 hook 事件，并把 statusLine 包装成 <code className="inline">~/.meowo/statusline.sh</code>，以便拿到准确的 Context 百分比。写入是原子的；前提是相应 CLI 已完成首次运行或登录并生成配置目录。</span>
      </div>
      <p>接入后，新会话会自动出现在窗口里。Claude Code 本身见 <a href={DOCS_CLAUDE_CODE} target="_blank" rel="noopener noreferrer">官方文档</a>。</p>

      <h2 id="manual">手动接入 Claude Code（可选）</h2>
      <p>不想先启动 app，或者要写入自定义的 settings 路径时，可以手动挂：</p>
      <div className="codeblock"><pre>{`# 在仓库根目录执行。
# 1. 编译 meowo-reporter（Rust workspace 根在 app/src-tauri）
(cd app/src-tauri && cargo build --release -p meowo-reporter)

# 2. 接入 ~/.claude/settings.json 的 hooks（用绝对路径）
# Windows：
bun scripts/install-hooks.mjs "<仓库绝对路径>/app/src-tauri/target/release/meowo-reporter.exe"
# macOS / Linux：
bun scripts/install-hooks.mjs "<仓库绝对路径>/app/src-tauri/target/release/meowo-reporter"`}</pre></div>
      <p>脚本会把 reporter 挂到需要的 hook 事件上（SessionStart / UserPromptSubmit / PostToolUse / Stop / SessionEnd / PermissionRequest，以及 PreToolUse 的 AskUserQuestion / ExitPlanMode；普通 hook 带 5s 超时，PermissionRequest 要等你审批，为 310s）。用同一个路径重复运行不会重复追加，也不会破坏已有的 hooks。</p>
      <div className="callout">
        <span className="ci"><InfoIcon /></span>
        <span>这个脚本只管 Claude Code。codex、kimi、antigravity、qwen-code 的接入走各自 CLI 的原生 hook 配置（hook 命令带 <code className="inline">--provider ...</code>）；opencode 在 <code className="inline">~/.config/opencode/plugin/</code> 下生成桥接插件；grok 无 hook。它们都不经过这个脚本。</span>
      </div>

      <h2 id="troubleshoot">首次打开排查</h2>
      <ul>
        <li><strong>Windows SmartScreen 提示</strong>：Windows 安装包暂时没有代码签名，提示「Windows 已保护你的电脑」时点「更多信息」→「仍要运行」即可。应用内自动更新另有 minisign 签名校验。</li>
        <li><strong>CLI 未安装或未登录</strong>：在「<strong>设置 → Agent</strong>」里安装对应 CLI。Antigravity CLI 需在 <code className="inline">agy</code> 自己的界面里登录，其余深度档（除 Qwen Code 外）可在 Meowo 里登录。</li>
        <li><strong>hook 缺失或状态不刷新</strong>：CLI 升级或配置被其他工具覆盖后，打开「<strong>设置 → Agent</strong>」执行接入修复即可幂等补齐 hooks。</li>
        <li><strong>macOS「自动化」授权弹窗</strong>：首次使用外部终端（Terminal / iTerm2）打开会话时系统会请求授权，允许即可。</li>
      </ul>

      <h2 id="external">外部会话</h2>
      <p>不是在 Meowo 里启动的会话（例如你在自己终端里直接跑的 CLI）<strong>默认关闭显示</strong>，让侧栏保持清爽。</p>
      <p>如果想把它们和托管会话放在一起查看，请到「<strong>设置 → 会话 → 显示外部会话</strong>」打开开关，开启后它们用过的文件夹也会出现在列表里。外部会话的通知是单独开关，位于「<strong>设置 → 通知</strong>」，同样默认关闭。</p>

      <h2 id="browser">浏览器工具</h2>
      <p><strong>Claude Code、Codex、Kimi、Antigravity CLI 和 OpenCode</strong> 会话可以操作右侧面板里的浏览器：打开网页、点击、输入、读取内容和截图。对话里的 <code className="inline">localhost</code> 链接也会直接在这个面板打开。</p>
      <ul>
        <li>Agent 操作页面时会显示状态提示并暂缓你的点击，随时点「<strong>接管</strong>」即可让它停下。</li>
        <li>浏览器工具默认开启；在设置里关闭后，正在运行的会话在下次调用浏览器工具时就会被拦截。</li>
      </ul>

      <h2 id="remote">移动端与 P2P 直连</h2>
      <p>打开「<strong>设置 → 移动端</strong>」开启远程访问后，用手机浏览器扫二维码即可配对使用，无需安装 App。提供两条连接路径：</p>

      <h3>路径 1：局域网 / Tailscale（高级 › 绑定网卡）</h3>
      <ol>
        <li>在「<strong>设置 → 移动端</strong>」打开「开启远程访问」，默认端口 <code className="inline">18620</code>。</li>
        <li>在「<strong>高级 › 绑定网卡</strong>」里推荐选择「<strong>仅 Tailscale（推荐）</strong>」；同一 Wi-Fi 下也可绑定所有网卡。</li>
        <li>用手机扫码或复制地址到浏览器打开。重新生成访问令牌后，已配对手机需要重新扫码。</li>
      </ol>

      <h3>路径 2：P2P 直连 / 自建中转（高级 › P2P 直连）</h3>
      <ol>
        <li>在「<strong>设置 → 移动端 → 高级</strong>」开启 <strong>P2P 直连</strong>（可使用默认直连服务地址，也可自建并填入完整的 HTTPS 地址）。</li>
        <li>可选：复杂网络环境直连不通时，填入自建 TURN 中转服务器（格式 <code className="inline">turn://密钥@地址:端口</code>），并可点「<strong>复制分享链接</strong>」分享配置。</li>
        <li>等状态显示「<strong>已连接</strong>」后，扫「设置 → 移动端」里的直连二维码，或在 Safari / Chrome 粘贴配对链接。</li>
      </ol>

      <h3>Bark 推送通知</h3>
      <p>需要使用 <a href="https://github.com/Finb/Bark" target="_blank" rel="noopener noreferrer">Bark</a>（iPhone App）推送时，请到「<strong>设置 → 通知</strong>」填写 Bark 地址（<code className="inline">https://api.day.app/你的key</code>）并点「发一条测试」确认。</p>

      <div className="callout">
        <span className="ci"><InfoIcon /></span>
        <span>路径 1（局域网 / Tailscale）为明文 HTTP，不可信网络里请优先绑定 Tailscale。重新生成令牌后，已配对的手机都要重新扫码。开启 Bark 后，推送内容（会话标题、Agent 最后一句话、打开会话的链接）会经过 Bark 服务器转发。</span>
      </div>

      <h2 id="data">数据与配置</h2>
      <ul>
        <li><strong>数据库</strong>：<code className="inline">~/.meowo/board.db</code>（SQLite，WAL）。可用 <code className="inline">MEOWO_DB</code> 覆盖路径。</li>
        <li><strong>应用设置</strong>：<code className="inline">~/.meowo/settings.json</code>。通知、主题、界面缩放、灵动岛、移动端远程、外部会话和更新通道等全部设置项都在这里。</li>
        <li><strong>诊断日志</strong>：<code className="inline">~/.meowo/logs/meowo.log</code>（安装版）。设置里可以导出，反馈问题时附上。</li>
        <li><strong>用量缓存</strong>：<code className="inline">~/.meowo/usage-cache.json</code>。</li>
        <li><strong>statusLine 包装脚本</strong>：<code className="inline">~/.meowo/statusline.sh</code>。由 app 生成和维护，不用手改。</li>
        <li><strong>首次导入标记</strong>：<code className="inline">~/.meowo/imported.json</code>。删掉它，下次启动会重新导入最近的历史会话。</li>
      </ul>
    </article>
  );
}

export default function DocsContent({ lang }: { lang: Lang }) {
  const head = HEAD[lang];
  const toc = TOC[lang];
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
          <div className="doc-layout">
            <nav className="doc-toc" aria-label={head.toc}>
              <div className="toc-title">{head.toc}</div>
              {toc.map((t) => (
                <a key={t.id} href={`#${t.id}`}>{t.label}</a>
              ))}
            </nav>
            <details className="doc-toc-mobile">
              <summary>
                <span>{head.toc}</span>
                <PlusIcon className="chev" />
              </summary>
              <nav className="doc-toc-mobile-links" aria-label={head.toc}>
                {toc.map((t) => (
                  <a key={t.id} href={`#${t.id}`}>{t.label}</a>
                ))}
              </nav>
            </details>
            {lang === "en" ? <EnDocs /> : <ZhDocs />}
          </div>
        </div>
      </section>
    </main>
  );
}
