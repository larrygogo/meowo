// 截图验收（任务 20261114-tui-model-switch）：四家原生 TUI 会话的模型 / 模式数据。
// 能力表与启动选项直接用 src/test/agents.ts（与后端插件声明同源的那份），模型清单与 CLI 默认值
// 照本机 CLI 配置与后端解析器的真实形状造（codex models_cache.json、kimi config.toml、
// antigravity `agy models` 的 id 与显示名（取自 plugins/antigravity/models.rs 的解析样例）、opencode `models --verbose` 的 provider/model）。
// ?state=idle|running|lead|open|notnow|ready|readback|sandbox|termqueued 决定会话状态与切换结果；?modes=approval:yolo,collaboration:plan
// 覆盖会话当前档（第四轮 L6 拍手机各档图标）；?cfg=proxy 让 CLI 配置的模型不在清单里（第四轮 M1）。
import { chatUi, descriptors } from "../src/test/agents";
import { makeSession } from "../src/demo/data";
import { CHAT_SESSION_ID } from "./fixtures";
import frames from "../src/test/fixtures/composer-frames.json";

/** 输入框为空的真机帧（重启型切换前要先确认 TUI 输入框是空的）。 */
const EMPTY_FRAME: Partial<Record<TmsProvider, string>> = { codex: "codex-0.167-03", kimi: "kimi-2.6-k2-1", antigravity: "antigravity-1.5.18-empty-idle" };

export type TmsProvider = "codex" | "kimi" | "antigravity" | "opencode";
export const TMS_PROVIDERS: TmsProvider[] = ["codex", "kimi", "antigravity", "opencode"];

const entry = (id: string, label: string, extra: Record<string, unknown> = {}) =>
  ({ id, label, group: null, efforts: [], default_effort: null, is_default: false, uncertain: false, ...extra });

const CATALOG: Record<TmsProvider, ReturnType<typeof entry>[]> = {
  codex: [
    entry("gpt-6.1-sol", "GPT-6.1-Sol"),
    entry("gpt-6-astra", "GPT-6-Astra"),
    entry("gpt-6.1-terra", "GPT-6.1 Terra"),
    entry("gpt-6-sol", "GPT-6-Sol"),
    entry("gpt-6-luna", "GPT-6-Luna"),
    entry("gpt-5.6-sol", "GPT-5.6-Sol"),
    entry("gpt-5.6-terra", "GPT-5.6-Terra", { is_default: true, default_effort: "high" }),
    entry("gpt-5.6-luna", "GPT-5.6-Luna"),
  ],
  kimi: [
    entry("kimi-code/kimi-for-coding", "K2.8 Preview", { group: "managed:kimi-code" }),
    entry("kimi-code/kimi-for-coding-highspeed", "K2.7 Code Highspeed", { group: "managed:kimi-code" }),
    entry("kimi-code/k3", "K3", { group: "managed:kimi-code", efforts: ["low", "medium", "high"] }),
    entry("kimi-code/k3-256k", "K3-256k", { group: "managed:kimi-code" }),
    entry("kimi-code/k3.1-pro", "K3.1 Pro", { group: "managed:kimi-code", efforts: ["low", "medium", "high", "max"], default_effort: "high", is_default: true }),
    entry("kimi-code/k3.1-pro-highspeed", "K3.1 Pro Highspeed 2x Usage Cost", { group: "managed:kimi-code" }),
  ],
  antigravity: [
    entry("gemini-4-neon-high", "Gemini 4 Neon (High)", { is_default: true }),
    entry("gemini-3.8-flash-low", "Gemini 3.8 Flash (Low)"),
  ],
  opencode: [
    entry("tensorfold/Qwen3.8-Flash-Next", "Qwen3.8 Flash Next", { group: "tensorfold", is_default: true }),
    entry("tensorfold/Qwen3.8-Max", "Qwen3.8 Max", { group: "tensorfold" }),
    entry("opencode/big-pickle", "Big Pickle", { group: "opencode" }),
    entry("opencode/grok-code", "Grok Code Fast 1", { group: "opencode" }),
    entry("opencode/gpt-5.6-nano", "GPT-5.6 Nano", { group: "opencode" }),
  ],
};

const DEFAULTS: Record<TmsProvider, { model: string | null; choices: Record<string, string>; reasoning_levels?: string[] }> = {
  codex: {
    model: "gpt-5.6-terra", choices: { approval: "ask", effort: "xhigh" },
    reasoning_levels: ["low", "medium", "high", "xhigh", "max", "ultra", "persistent"],
  },
  // Kimi 配置默认 yolo：「每步都问」没有启动参数，应显示为置灰（configLocked）。
  kimi: { model: "kimi-code/k3.1-pro", choices: { permission: "yolo" } },
  antigravity: { model: "gemini-4-neon-high", choices: { approval: "auto" } },
  opencode: { model: "tensorfold/Qwen3.8-Flash-Next", choices: { agent: "build" } },
};

const MODES: Record<TmsProvider, { dimension: string; value: string }[]> = {
  codex: [{ dimension: "approval", value: "ask" }, { dimension: "collaboration", value: "default" }],
  kimi: [{ dimension: "permission", value: "yolo" }, { dimension: "work", value: "default" }],
  antigravity: [{ dimension: "approval", value: "auto" }],
  opencode: [{ dimension: "agent", value: "build" }],
};

const MODEL_LABEL: Record<TmsProvider, string> = {
  codex: "GPT-5.6-Terra",
  kimi: "K3.1 Pro",
  antigravity: "Gemini 4 Neon (High)",
  opencode: "Qwen3.8 Flash Next",
};

export function tmsProviderOf(scene: string): TmsProvider {
  const hit = TMS_PROVIDERS.find((p) => scene.endsWith("-" + p));
  if (!hit) throw new Error("未知 provider：" + scene);
  return hit;
}

/** 新建页 / 对话页共用：能力表、启动选项、模型清单、CLI 默认值、自定义 agent。 */
export function tmsCommonMock(provider: TmsProvider, cfg?: string | null) {
  return (cmd: string, args: unknown): unknown => {
    const p = (args as { provider?: string } | undefined)?.provider ?? provider;
    switch (cmd) {
      case "list_agents":
        return descriptors(["claude", "codex", "kimi", "antigravity", "opencode"]);
      case "agent_chat_ui":
        return chatUi(p);
      case "agent_model_catalog":
        return CATALOG[p as TmsProvider] ?? [];
      case "agent_launch_defaults": {
        const defaults = DEFAULTS[p as TmsProvider] ?? { model: null, choices: {} };
        // 第三方 / 旧模型写在 CLI 配置里、不在清单里（做空 M1 的 my-proxy-model 用例）。
        return cfg === "proxy" ? { ...defaults, model: "my-proxy-model" } : defaults;
      }
      case "agent_dynamic_mode_choices":
        return p === "opencode" ? [{ option: "agent", id: "review", label: "review" }] : [];
      case "check_provider_hooks":
        return "installed";
      case "recent_cwds":
        // 给满 6 个：手机新建页一排只放当前 + 3 个快捷项，其余要从底部面板选，少了拍不出这一层。
        return ["web-app", "billing-service", "design-system", "infra", "mobile-shell", "docs-site"].map((name) => "C:\\Users\\demo\\workspace\\" + name);
      default:
        return undefined;
    }
  };
}

/** 对话页：会话状态 + 切换结果。chat 是 chatMock(lang)。 */
export function tmsChatMock(provider: TmsProvider, state: string, chat: (cmd: string) => unknown, modes?: string | null) {
  const common = tmsCommonMock(provider);
  // ?modes=dim:value,dim:value 覆盖会话当前档。
  const overrides = Object.fromEntries((modes ?? "").split(",").filter(Boolean).map((pair) => pair.split(":") as [string, string]));
  // sandbox：会话本来是「只读」，apply 返回 restarted（带沙箱重开）之后读回的是新档「必要时询问」。
  let reopened = false;
  const sandboxStart: Record<string, string> = state === "sandbox" ? { approval: "readOnly" } : {};
  const modesNow = () => MODES[provider].map((mode) => ({ ...mode, value: overrides[mode.dimension] ?? (reopened ? undefined : sandboxStart[mode.dimension]) ?? mode.value }));
  return (cmd: string, args: unknown): unknown => {
    const hit = common(cmd, args);
    if (hit !== undefined) return hit;
    switch (cmd) {
      case "get_chat_history": {
        const base = chat(cmd) as Record<string, unknown>;
        return {
          ...base,
          provider,
          status: state === "running" ? "running" : "waiting",
          pendingReview: null,
          connected: state !== "open",
          model: MODEL_LABEL[provider],
          effort: provider === "kimi" ? "high" : null,
          agentModes: modesNow(),
          contextPct: provider === "codex" || provider === "kimi" ? 18 : null,
          contextWindow: provider === "kimi" ? 262_144 : provider === "codex" ? 400_000 : null,
          items: (base.items as unknown[]).slice(0, -1),
        };
      }
      case "pending_interaction":
        return { approval: null, question: null };
      case "get_live_sessions_page": {
        const rows = chat(cmd) as ReturnType<typeof makeSession>[];
        return rows.map((row) => row.session.id === CHAT_SESSION_ID
          ? { ...row, provider, pending_review: null, session: { ...row.session, status: state === "running" ? "running" : "waiting" }, connected: state !== "open" }
          : row);
      }
      case "session_live_settings":
        return null;
      case "queue_session_settings": {
        const request = (args as { request: Record<string, unknown> }).request;
        const waitFor = state === "lead" ? "lead" : state === "open" ? "open" : undefined;
        return waitFor ? { ...request, waitFor } : request;
      }
      // 只含终端项的排队、回合已结束（第六轮 L4）：队列里排着 Kimi「计划：开」。取走那一步一直返回空，
      // 对话页不会把它执行掉，提示定格在「打开这个会话后切换到「计划：开」」。
      case "queued_session_settings":
        return state === "termqueued"
          ? { label: "计划：开", modes: { work: "plan" }, terminal: [{ kind: "mode", dimension: "work", value: "plan", inputs: [{ data: "/plan on", submit: true }] }] }
          : null;
      case "take_queued_session_settings":
        return null;
      case "apply_session_settings":
        if (state === "lead" || state === "open") return { kind: "queued", sessionId: CHAT_SESSION_ID, confirmed: false, reason: null };
        // 会话服务还没握手（刚打开的 Codex）：前端放回宿主队列，提示「会话就绪后切换到「X」」（做空 R5）。
        if (state === "ready") throw "settings/server_not_ready";
        // OpenCode 只切 agent：CLI 换上该 agent 记住的模型，后端从底栏当场读回（outcome.model，真机第四轮问题 3）。
        if (state === "readback" && !(args as { model?: string | null }).model) return { kind: "applied", sessionId: CHAT_SESSION_ID, confirmed: true, reason: null, model: "Big Pickle" };
        // Codex 会话内切进 workspace-write 档、进程没带 Windows 沙箱参数：带参重开会话并说明原因。
        if (state === "sandbox") reopened = true;
        if (state === "sandbox") return { kind: "restarted", sessionId: CHAT_SESSION_ID, confirmed: true, reason: "settings/sandbox_reopen" };
        if (state === "notnow") return { kind: "not_now", sessionId: CHAT_SESSION_ID, confirmed: false, reason: "settings/background_busy" };
        return { kind: "applied", sessionId: CHAT_SESSION_ID, confirmed: true, reason: null };
      case "managed_terminal_frame": {
        // ?frame=<样例帧名>：终端输入框里是这一帧真机画面（拍「终端草稿读不全」的错误条用）。
        const named = new URLSearchParams(location.search).get("frame");
        type Frame = { name: string; lines: string[]; cols?: number; cursor?: { row: number; col: number; visible: boolean; dim: boolean } };
        const frame = (frames as { frames: Frame[] }).frames.find((f) => f.name === (named ?? EMPTY_FRAME[provider]));
        if (!frame) return null;
        return named
          ? { lines: frame.lines, cursorRow: frame.cursor?.row ?? 0, cursorCol: frame.cursor?.col ?? 0, cursorVisible: frame.cursor?.visible ?? false, cursorDim: frame.cursor?.dim ?? false, cols: frame.cols }
          : { lines: frame.lines, cursorRow: 0, cursorCol: 0, cursorVisible: true };
      }
      case "managed_terminal_screen":
        return [];
      default:
        return undefined;
    }
  };
}
