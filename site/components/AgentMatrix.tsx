// 功能页「Agent 能力对照」。每一格均已核对后端插件源码（2026-12）：
// - 深度档共 7 家：Claude Code、Codex、Kimi Code、Antigravity CLI、OpenCode，以及 Grok、Qwen Code（表下另列）
// - 基础档共 36 款（catalog.rs）
// - 提问卡作答：7 家深度档均声明 broker_question()；Claude/Kimi 支持终端 + 对话，Codex/Antigravity/OpenCode 仅对话界面
// - Agent 操作浏览器：声明 mcp_attach() 的 5 家（含 OpenCode 的 OPENCODE_CONFIG_CONTENT 注入）
// - 额度读数：Antigravity 仅 Windows（cfg!(target_os = "windows")，macOS 不注册 account()）；OpenCode 仅 OpenCode Go
// - API 中转：Antigravity 支持（AGY_LLM_GATEWAY_*），且官方与中转共享 conversations/；Kimi 仅新版 CLI
// - 多账号：Claude/Codex/Kimi/OpenCode/Grok 支持；Antigravity 单官方账号（但支持 API 中转）；Qwen Code 暂未接入
import type { Lang } from "@/lib/i18n";
import { AgentLogo, type ProviderId } from "./SupportedAgents";

type Cell = boolean | string;
type Row = { label: string; cells: [Cell, Cell, Cell, Cell, Cell] };

const AGENTS: { id: ProviderId; name: string }[] = [
  { id: "claude", name: "Claude Code" },
  { id: "codex", name: "Codex" },
  { id: "kimi", name: "Kimi Code" },
  { id: "antigravity", name: "Antigravity CLI" },
  { id: "opencode", name: "OpenCode" },
];

const ROWS: Record<
  Lang,
  {
    groups: { title: string; rows: Row[] }[];
    note: string;
    yes: string;
    no: string;
    caption: string;
    extraTitle: string;
    extraLead: string;
    extraItems: { name: string; desc: string }[];
  }
> = {
  zh: {
    caption: "五家核心深度档 Agent 能力对照",
    yes: "支持",
    no: "不支持",
    note: "取自 Meowo 里各家插件的能力声明。CLI 自身更新后可能变化，以应用设置页的显示为准。",
    extraTitle: "更多已接入的 CLI（另外 2 家深度档 + 36 款基础档）",
    extraLead: "除上表 5 家外，Meowo 还提供另外 2 家深度档（已接 ACP 对话界面）与 36 款基础档 CLI（终端托管与状态接入）。",
    extraItems: [
      {
        name: "Grok（深度档）",
        desc: "无 hook（靠 CLI 自报），支持在 Meowo 里登录、多账号（GROK_HOME 隔离，跨账号不迁移会话）、API 中转（xAI 路由）和对话界面提问卡；暂不支持面板浏览器、额度读数、上下文用量与代理配置。",
      },
      {
        name: "Qwen Code（深度档）",
        desc: "Claude 兼容 hooks + ACP 对话界面（qwen --acp），支持对话界面提问卡和上下文用量；暂未接入登录/多账号、API 中转、面板浏览器与代理配置。",
      },
      {
        name: "36 款基础档 CLI",
        desc: "包含 GitHub Copilot、Cursor、Aider、Goose、Cline、Continue、Droid、Kiro、Amp、Trae、CodeBuddy、Qoder CLI、ZCode 等，可在 Meowo 托管终端内统一管理和查看。",
      },
    ],
    groups: [
      {
        title: "接入与登录",
        rows: [
          { label: "怎么接入", cells: ["hooks + 状态栏", "hooks", "hooks", "hooks", "桥接插件"] },
          { label: "在 Meowo 里登录", cells: ["支持", "支持", "支持", "在 agy 里登录", "支持"] },
        ],
      },
      {
        title: "对话窗",
        rows: [
          { label: "在卡片上回答提问", cells: [true, "仅对话界面", true, "仅对话界面", "仅对话界面"] },
          { label: "Agent 操作面板浏览器", cells: [true, true, true, true, true] },
          { label: "上下文用量", cells: [true, true, true, true, false] },
        ],
      },
      {
        title: "账号与额度",
        rows: [
          { label: "额度读数", cells: ["官方账号登录时", "ChatGPT 登录时", "官方账号登录时", "Windows", "OpenCode Go"] },
          { label: "多个官方账号", cells: [true, true, true, false, true] },
          { label: "切账号时运行中的会话一起切", cells: [true, true, true, "官方与中转互切", false] },
          { label: "API 中转", cells: [true, true, "仅新版", true, true] },
        ],
      },
      {
        title: "网络代理",
        rows: [
          { label: "HTTP 代理", cells: [true, true, true, true, true] },
          { label: "SOCKS 代理", cells: [false, false, true, true, false] },
          { label: "代理对你自己在终端里开的会话也生效", cells: [true, false, false, false, false] },
        ],
      },
    ],
  },
  en: {
    caption: "Capability comparison for the five main deep-tier agents",
    yes: "Supported",
    no: "Not supported",
    note: "Taken from each agent plugin's declared capabilities in Meowo. Things may change as CLIs update; Settings shows what applies to you.",
    extraTitle: "More supported CLIs (2 more deep-tier + 36 basic-tier)",
    extraLead: "Beyond the five above, Meowo includes two more deep-tier agents with ACP chat views plus 36 basic-tier CLIs with managed terminal integration.",
    extraItems: [
      {
        name: "Grok (deep-tier)",
        desc: "Hookless (CLI self-report). Supports sign-in from Meowo, multiple accounts (isolated via GROK_HOME; sessions don't migrate across accounts), API relay (xAI route) and question cards in chat view. No panel browser, quota readout, context usage or proxy spec yet.",
      },
      {
        name: "Qwen Code (deep-tier)",
        desc: "Claude-family hooks plus ACP chat view (qwen --acp), with question cards in chat view and context usage. No account management, API relay, panel browser or proxy spec yet.",
      },
      {
        name: "36 basic-tier CLIs",
        desc: "Includes GitHub Copilot, Cursor, Aider, Goose, Cline, Continue, Droid, Kiro, Amp, Trae, CodeBuddy, Qoder CLI, ZCode and more, managed in Meowo's hosted terminal.",
      },
    ],
    groups: [
      {
        title: "Connect & sign in",
        rows: [
          { label: "How it connects", cells: ["hooks + statusline", "hooks", "hooks", "hooks", "bridge plugin"] },
          { label: "Sign in from Meowo", cells: ["yes", "yes", "yes", "inside agy", "yes"] },
        ],
      },
      {
        title: "Chat window",
        rows: [
          { label: "Answer questions on the card", cells: [true, "chat view only", true, "chat view only", "chat view only"] },
          { label: "Agent operates the panel browser", cells: [true, true, true, true, true] },
          { label: "Context usage", cells: [true, true, true, true, false] },
        ],
      },
      {
        title: "Accounts & quota",
        rows: [
          { label: "Quota readout", cells: ["with official sign-in", "with ChatGPT sign-in", "with official sign-in", "Windows", "OpenCode Go"] },
          { label: "Multiple official accounts", cells: [true, true, true, false, true] },
          { label: "Running sessions follow switch", cells: [true, true, true, "official ↔ relay", false] },
          { label: "API relay", cells: [true, true, "modern only", true, true] },
        ],
      },
      {
        title: "Network proxy",
        rows: [
          { label: "HTTP proxy", cells: [true, true, true, true, true] },
          { label: "SOCKS proxy", cells: [false, false, true, true, false] },
          { label: "Proxy also applies to sessions you start in your own terminal", cells: [true, false, false, false, false] },
        ],
      },
    ],
  },
};

function CellView({ cell, yes, no }: { cell: Cell; yes: string; no: string }) {
  if (cell === true) return <span className="am-yes" role="img" aria-label={yes}>●</span>;
  if (cell === false) return <span className="am-no" role="img" aria-label={no}>–</span>;
  return <span className="am-text">{cell}</span>;
}

export default function AgentMatrix({ lang }: { lang: Lang }) {
  const t = ROWS[lang];
  return (
    <div className="am">
      <div className="am-scroll">
        <table>
          <caption className="sr-only">{t.caption}</caption>
          <thead>
            <tr>
              <th scope="col" />
              {AGENTS.map((a) => (
                <th key={a.id} scope="col">
                  <span className="am-agent">
                    <AgentLogo id={a.id} size={26} />
                    {a.name}
                  </span>
                </th>
              ))}
            </tr>
          </thead>
          {t.groups.map((g) => (
            <tbody key={g.title}>
              <tr className="am-group">
                <th scope="colgroup" colSpan={6}>{g.title}</th>
              </tr>
              {g.rows.map((r) => (
                <tr key={r.label}>
                  <th scope="row">{r.label}</th>
                  {r.cells.map((cell, i) => (
                    <td key={AGENTS[i].id}>
                      <CellView cell={cell} yes={t.yes} no={t.no} />
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          ))}
        </table>
      </div>
      <div className="am-extra">
        <h3>{t.extraTitle}</h3>
        <p>{t.extraLead}</p>
        <ul>
          {t.extraItems.map((item) => (
            <li key={item.name}>
              <strong>{item.name}</strong>
              {lang === "zh" ? "：" : ": "}
              {item.desc}
            </li>
          ))}
        </ul>
      </div>
      <p className="am-note">{t.note}</p>
    </div>
  );
}
