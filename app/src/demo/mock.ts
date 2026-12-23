// demo 专用:用 @tauri-apps/api/mocks 拦截全部 IPC,数据源是内存 store。
// 舞台状态(窗口形态/字幕/收尾)也放这里,分镜动作改完 notify() 即驱动 React 重渲染。
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { Settings, type ProviderAccountPayload, type ProviderUsage } from "../api";
import { Item } from "./data";

export type StageMode = "normal" | "docking" | "strip" | "expanded";

export type Store = {
  sessions: Item[];
  stage: { mode: StageMode; caption: string | null; finale: boolean; glow: boolean };
  settings: Settings;
};

export const store: Store = {
  sessions: [],
  stage: { mode: "normal", caption: null, finale: false, glow: false },
  settings: {
    notifications_enabled: true,
    attention_flash_enabled: true,
    notify_external_sessions: false,
    worktree_auto_clean: false,
    idle_compact_min: 100000,
    auto_compact_at: 0,
    show_external_sessions: false,
    auto_update_enabled: true,
    theme: "dark",
    opacity: 100,
    ui_scale: 100,
    resume_terminal: "wt",
    language: "zh",
    terminal_open_mode: "card",
    session_open_in: "terminal",
    card_menu_mode: "button",
    profile_switch_running: "ask",
    usage_polling_disabled: [],
    agent_ui: {},
    agent_default_ui: "chat",
    hooks_off: [],
    preview_enabled: true,
    click_through_enabled: false,
    browser_agent: true,
    terminal_font_size: 12,
    terminal_line_height: "normal",
    terminal_scrollback: 5000,
    chat_content_width: "fixed",
    sticker_style: "flat",
    sticker_color: "neutral",
    island_compact: "counts",
    island_visible: true,
    island_strip: false,
    island_auto_strip: true,
    island_alerts: ["waiting", "approval", "question", "error"],
    notify_kinds: ["waiting", "approval", "question", "error"],
    island_alert_seconds: 6,
    sticker_quota_providers: ["claude", "codex"],
    default_agent: "claude",
    proxy: { mode: "system", url: "", per_agent: {} },
    remote_access_enabled: false,
    remote_access_port: 18620,
    remote_access_bind: "all",
    remote_direct_relay_enabled: false,
    remote_preview_enabled: true,
    remote_access_token: "",
    bark_url: "",
    workspace_order: [],
    // 演示：固定了一个常用工作区（工作区页签标图钉、分组头标图钉）。
    pinned_workspaces: ["C:\\Users\\demo\\workspace\\web-app"],
    keep_awake_while_running: true,
    keep_awake_for_lead_gate: true,
    notification_sound: true,
  },
};

export const DEMO_INSTALLED_AGENTS = [
  { id: "claude", display_name: "Claude Code", installed: true, supports_profiles: true, supports_account: true, install_mode: "app" },
  { id: "codex", display_name: "Codex", installed: true, install_mode: "app" },
  { id: "kimi", display_name: "Kimi Code", installed: true, install_mode: "app" },
  { id: "antigravity", display_name: "Antigravity CLI", installed: true, install_mode: "app" },
];
const DEMO_MISSING_AGENTS = [
  { id: "opencode", display_name: "OpenCode", installed: false, install_mode: "app", homepage: "https://opencode.ai" },
  { id: "qwen-code", display_name: "Qwen Code", installed: false, install_mode: "terminal", homepage: "https://qwenlm.github.io/qwen-code-docs/" },
  { id: "codebuddy", display_name: "CodeBuddy", installed: false, install_mode: "terminal", homepage: "https://www.codebuddy.ai" },
  { id: "openclaude", display_name: "OpenClaude", installed: false, install_mode: "link", homepage: "https://github.com/Gitlawb/openclaude" },
];

const subs = new Set<() => void>();
export function subscribe(fn: () => void): () => void {
  subs.add(fn);
  return () => subs.delete(fn);
}
export function notify(): void {
  subs.forEach((f) => f());
}

function mkUsage(fiveH: number, sevenD: number, model?: { label: string; pct: number }): ProviderUsage {
  return {
    lanes: [
      { kind: "five_hour", used_pct: fiveH, used: null, limit: null, unit: null, resets_at: "2026-06-18T20:00:00Z" },
      { kind: "seven_day", used_pct: sevenD, used: null, limit: null, unit: null, resets_at: "2026-06-24T08:00:00Z" },
      ...(model ? [{ kind: "model_weekly" as const, used_pct: model.pct, used: null, limit: null, unit: null, resets_at: "2026-06-24T08:00:00Z", label: model.label }] : []),
    ],
    note: null,
  };
}

function mkAccount(provider: string, fiveH: number, sevenD: number): ProviderAccountPayload {
  return {
    provider,
    account: { email: "demo@example.com", display_name: "Demo User", organization: null, plan: "Pro", login_label: null },
    usage: mkUsage(fiveH, sevenD),
    usage_supported: true,
  };
}

/// 某段演示额外要的接口（对话窗演示要会话历史、审批等）：返回 undefined 表示不管，落回下面的公共表。
type ExtraMock = (cmd: string, args: unknown) => unknown;
let extraMock: ExtraMock | null = null;
export function setExtraMock(fn: ExtraMock): void {
  extraMock = fn;
}

/// claude 对话页的能力表：内置命令 + 一条「项目里发现的自定义命令」，让补全菜单的两类来源都露脸。
/// 单独导出：截图 harness 要在这份上补字段（屏幕识别规则、权限模式可选项）。
export function demoChatUi(): Record<string, unknown> {
  return {
    slash_commands: [
      ...["/clear", "/compact", "/config", "/cost", "/help", "/init", "/mcp", "/memory", "/model", "/resume", "/review", "/status"]
        .map((name) => ({ name, description: null, source: "builtin" })),
      { name: "/deploy", description: "部署到预发环境", source: "project" },
    ].sort((a, b) => a.name.localeCompare(b.name)),
    compact_command: "/compact",
    model_presets: [
      { id: "fable", label: "Fable 5" },
      { id: "opus", label: "Opus 5" },
      { id: "sonnet", label: "Sonnet 5" },
      { id: "haiku", label: "Haiku 4.5" },
      { id: "opusplan", label: "Opus Plan" },
    ],
    mode_controls: [{ dimension: "permission", cycle_input: "\u001b[Z", options: [], screen_markers: [] }],
    menu_slash_commands: ["/config", "/mcp", "/memory", "/model", "/resume"],
    startup_attention_markers: ["do you trust the files in this folder", "do you trust the contents of this directory", "trust this folder", "workspace not trusted", "workspace trust dialog"],
    selector_anchors: [{ marker: "type something", kind: "input" }, { marker: "chat about this", kind: "chat" }],
    interrupt_input: "\x1b",
    interrupt_presses: 1,
    runtime_commands_pending: false,
    attachment_mention: true,
    clipboard_image_paste: "\\[Image #\\d",
    clipboard_paste_input: "\x16",
    version: "2.1.215 (Claude Code)",
  };
}

export function installMocks(windowLabel = "main"): void {
  mockWindows(windowLabel);
  mockIPC((cmd, args) => {
    const extra = extraMock?.(cmd, args);
    if (extra !== undefined) return extra;
    switch (cmd) {
      case "host_os":
        return "windows";
      case "window_material":
        // 演示页与截图 harness 跑在普通浏览器里，没有系统材质。
        return "none";
      case "list_agents":
        // 后端 list_agents:agent 名单(展示名 + 安装态),前端 useAgents 取展示名并交叉过滤底栏配额。
        // demo 演示多 Agent:装了 Claude Code / Codex / Kimi / Antigravity CLI（不独尊 Claude）。
        return DEMO_INSTALLED_AGENTS;
      case "list_all_agents":
        // 设置 › Agent 的下拉：已装的在前，再加几家没装的，三种安装方式（后台一键、终端、只给官网）各有一家。
        return [...DEMO_INSTALLED_AGENTS, ...DEMO_MISSING_AGENTS];
      case "installs_in_progress":
        return [];
      case "installed_agent_versions":
      case "check_agent_updates":
      case "list_extensions":
      case "list_agent_extensions":
      case "list_forge_accounts":
      case "available_terminals":
      case "lead_provider_installations":
        // 设置页并入对话窗后，demo 对话窗内可直接点开设置页并搜索全部分区；补空表防子组件拿到 null 报错。
        return [];
      case "lead_workflow_installed":
        return false;
      case "team_workflow_state":
        return { enabled: false, activeProfile: null, profiles: [], overrides: {}, dirty: false };
      case "check_provider_hooks":
        return "installed";
      case "git_tool_status":
        return { found: true, path: "git", version: "2.47.0", userName: "Demo", userEmail: "demo@example.com", error: null };
      case "forge_accounts":
        return { accounts: [], credentialSupported: true, pending: null };
      case "remote_access_info":
        return { enabled: false, port: 18620, token: "demo-token", lastError: null, boundPort: null, ips: [] };
      case "agent_chat_ui":
        // 对话页能力按会话查询（真实后端由安装实况组装）。demo 只演 claude 的对话窗。
        return (args as { provider?: string })?.provider === "claude" ? demoChatUi() : null;
      case "get_settings":
        return store.settings;
      case "get_accounts": {
        // demo 假数据：Claude 与 Codex 都有账号与用量，底栏配额呈现多 provider。
        return [mkAccount("claude", 62, 38), mkAccount("codex", 45, 22)];
      }
      case "refresh_usage": {
        const a = args as { provider: string };
        if (a.provider === "claude") return mkUsage(62, 38, { label: "Fable", pct: 71 });
        if (a.provider === "codex") return mkUsage(45, 22);
        return { lanes: [], note: null };
      }
      case "list_profiles": {
        const a = args as { provider: string };
        if (a.provider !== "claude") return [];
        return [
          { id: null, name: "", active: true, account: mkAccount("claude", 62, 38).account },
          { id: "work", name: "Work", active: false, account: { email: "work@example.com", display_name: null, organization: null, plan: "Max", login_label: null } },
        ];
      }
      case "refresh_profile_usage":
        return mkUsage(27, 64, { label: "Fable", pct: 46 });
      case "get_live_sessions":
        return store.sessions;
      case "rename_session": {
        const a = args as { sessionId: string; title: string };
        const s = store.sessions.find((x) => x.session.cc_session_id === a.sessionId);
        if (s) s.task_title = a.title;
        notify();
        return null;
      }
      case "set_archived": {
        const a = args as { sessionId: number; archived: boolean };
        const s = store.sessions.find((x) => x.session.id === a.sessionId);
        if (s) {
          s.archived = a.archived;
          s.archived_at = a.archived ? Date.now() : null;
        }
        notify();
        return null;
      }
      case "plugin:event|listen":
        return 1;
      default:
        // focus_session / resume_session / snap_* / plugin:window|* 等一律 no-op
        return null;
    }
  });
}
