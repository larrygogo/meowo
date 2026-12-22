/// 输入框草稿：附件的形状、草稿在 localStorage 里的存取、正文加附件拼成发给 CLI 的文本。
///
/// 从 ChatWindow 拆出（对照 Kimi 把输入区状态与持久化放在 composer 自己的模块里）：这些都是
/// 不碰 React 的纯函数，单独放着可以脱离五千行的组件单测。
import type { AgentId } from "../../api";
import { commitDesktopDraft, restoreDesktopDrafts as restoreDrafts } from "./desktopDrafts";
import type { SessionSurface } from "../sessionSurface";

export type AnnotationBox = { x: number; y: number; w: number; h: number; note: string };
export type Attachment = { path: string; name: string; image: boolean;
  /** 字节数，仅粘贴来源有（File.size 现成）；文件选择器只给路径，拿大小要多一次 IPC，不值。 */
  size?: number;
  /** 再次标注从原图恢复可编辑的框。保留原说明块，用于辨认用户改过的正文。 */
  annotation?: { label: string; source: string; boxes: AnnotationBox[]; block: string };
};

/** 附件卡片的体积行。附件都是本地小文件，GB 档没有出场机会。 */
export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(bytes < 100 * 1024 ? 1 : 0)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}
const IMAGE_EXTENSIONS = new Set(["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg", "avif", "ico"]);

export function attachmentOf(path: string): Attachment {
  const name = path.split(/[\\/]/).pop() || path;
  const extension = name.includes(".") ? name.split(".").pop()!.toLowerCase() : "";
  return { path, name, image: IMAGE_EXTENSIONS.has(extension) };
}

/** 草稿持久化（localStorage）：关窗/重启不丢——此前只在内存 Map，窗口一关半屏提示词
 *  就没了（附件反而因落盘临时文件幸存）。只存正式会话（负数临时 id 认领后会换号）；
 *  LRU 保 20 条防膨胀。
 *  每会话一个 key：可同时开多个对话窗，整表「读-改-写」会让后写方覆盖先写方（另一窗
 *  草稿静默丢），各写各的 key 才没有竞态。 */
const DRAFTS_KEY = "meowo-chat-drafts"; // 旧版整表格式，首次读取时拆成按会话 key 后删除
const DRAFT_KEY_PREFIX = "meowo-chat-draft:";
export const restoreDesktopDrafts = () => restoreDrafts(DRAFT_KEY_PREFIX);
type StoredDraft = { prompt: string; attachments: Attachment[]; at?: number };
/** 校验一条草稿的形状；坏数据返回 null（当无草稿）。 */
function parseStoredDraft(value: unknown): { prompt: string; attachments: Attachment[] } | null {
  const draft = value as StoredDraft | null;
  if (typeof draft?.prompt !== "string") return null;
  const attachments = Array.isArray(draft.attachments)
    ? draft.attachments.filter((file) => file && typeof file.path === "string")
    : [];
  return { prompt: draft.prompt, attachments };
}
export function loadStoredDrafts(): Map<number, { prompt: string; attachments: Attachment[] }> {
  const map = new Map<number, { prompt: string; attachments: Attachment[] }>();
  try {
    // 旧版整表迁移：逐条落成按会话 key 再删整表；中途失败留下次启动再迁（整表还在）。
    const legacy = localStorage.getItem(DRAFTS_KEY);
    if (legacy) try {
      for (const [id, value] of Object.entries(JSON.parse(legacy) as Record<string, StoredDraft>)) {
        // 落盘用 parseStoredDraft 的规范化结果而不是原始 value——否则未清洗的
        // attachments(以及非数字 at)会被原样迁进新格式。at 非数字时按现在计,
        // 保证 LRU 清扫有可比较的时间戳。
        const parsed = parseStoredDraft(value);
        if (!parsed) continue;
        const at = typeof value?.at === "number" ? value.at : Date.now();
        localStorage.setItem(DRAFT_KEY_PREFIX + id, JSON.stringify({ ...parsed, at }));
      }
      localStorage.removeItem(DRAFTS_KEY);
    } catch { window.dispatchEvent(new Event("draft-save-error")); }
    for (let i = 0; i < localStorage.length; i++) {
      const key = localStorage.key(i);
      if (!key?.startsWith(DRAFT_KEY_PREFIX)) continue;
      const id = Number(key.slice(DRAFT_KEY_PREFIX.length));
      if (!Number.isSafeInteger(id)) continue;
      let draft;
      try { draft = parseStoredDraft(JSON.parse(localStorage.getItem(key) || "null")); } catch { continue; }
      if (draft) map.set(id, draft);
    }
  } catch { /* 坏数据当无草稿 */ }
  return map;
}

/** 写一条会话草稿（空草稿删条目，发送成功清空输入框即自动清理），再按 LRU 保 20 条。
 *  每个会话单独存。对话里换账号或引擎时，调用方会等到持久化成功再切换。 */
export async function saveStoredDraft(sessionId: number, prompt: string, attachments: Attachment[]): Promise<boolean> {
  const key = DRAFT_KEY_PREFIX + sessionId;
  try {
    const existing = localStorage.getItem(key);
    if (!prompt.trim() && attachments.length === 0) {
      if (existing === null) return true;
      localStorage.removeItem(key);
      return commitDesktopDraft(key, null, []);
    }
    const value = JSON.stringify({ prompt, attachments, at: Date.now() });
    localStorage.setItem(key, value);
    if (existing !== null) return commitDesktopDraft(key, value, []);
    // LRU 保 20 条：先收集再删——localStorage.key 按下标枚举，边删边数会跳项。
    const stored: { key: string; at: number }[] = [];
    for (let i = 0; i < localStorage.length; i++) {
      const key = localStorage.key(i);
      if (!key?.startsWith(DRAFT_KEY_PREFIX)) continue;
      let at = 0;
      try { at = (JSON.parse(localStorage.getItem(key) || "{}") as StoredDraft).at ?? 0; } catch { /* 坏数据排最旧 */ }
      stored.push({ key, at });
    }
    stored.sort((a, b) => b.at - a.at);
    const stale = stored.slice(20).map((item) => item.key);
    for (const removed of stale) localStorage.removeItem(removed);
    return commitDesktopDraft(key, value, stale);
  } catch {
    window.dispatchEvent(new Event("draft-save-error"));
    return false;
  }
}

/** 新建页草稿只记用户在新建页亲手改过的东西：没改过的项每次打开现取（设置里的默认 Agent、
 *  启动默认、最近目录），不能被打开时的快照盖住——设置页改了默认却不生效、启动时再把旧值写回去。 */
export type NewSessionDraft = {
  prompt: string;
  attachments: Attachment[];
  /** 正文与附件写给哪个工作区：带别的工作区预填打开时不恢复它们。 */
  promptCwd: string;
  /** 用户亲手选的工作区；空 = 没选过，照旧取最近目录。 */
  cwd: string;
  /** 用户亲手选的 Agent；null = 没选过，照旧按设置的默认 Agent。 */
  provider: AgentId | null;
  /** 各 Agent 改过的启动选项，只存与已保存默认值不同的项；null = 这一栏清回了默认（如模型选回「默认」）。 */
  opts: Record<string, Record<string, string | null>>;
  surfacePick: { provider: AgentId; surface: SessionSurface } | null;
};

const NEW_SESSION_DRAFT_KEY = "meowo-new-session-draft";
const emptyNewSessionDraft = (): NewSessionDraft => ({ prompt: "", attachments: [], promptCwd: "", cwd: "", provider: null, opts: {}, surfacePick: null });

/** 新建页没有正式会话 id 可挂靠，单独存一份；启动成功后整条清除，不把它带进下一条会话。 */
export function loadStoredNewSessionDraft(): NewSessionDraft | null {
  try {
    const raw = JSON.parse(localStorage.getItem(NEW_SESSION_DRAFT_KEY) ?? "null") as Record<string, unknown> | null;
    if (!raw || typeof raw !== "object" || Array.isArray(raw)) return null;
    const draft = emptyNewSessionDraft();
    if (typeof raw.prompt === "string") draft.prompt = raw.prompt;
    draft.attachments = parseStoredDraft({ prompt: draft.prompt, attachments: raw.attachments })?.attachments ?? [];
    if (typeof raw.promptCwd === "string") draft.promptCwd = raw.promptCwd;
    if (typeof raw.cwd === "string") draft.cwd = raw.cwd;
    if (typeof raw.provider === "string") draft.provider = raw.provider as AgentId;
    if (raw.opts && typeof raw.opts === "object" && !Array.isArray(raw.opts)) {
      for (const [provider, value] of Object.entries(raw.opts)) {
        if (!value || typeof value !== "object" || Array.isArray(value)) continue;
        draft.opts[provider] = Object.fromEntries(Object.entries(value).filter(
          (entry): entry is [string, string | null] => typeof entry[1] === "string" || entry[1] === null,
        ));
      }
    }
    const surface = raw.surfacePick as { provider?: unknown; surface?: unknown } | null;
    if (typeof surface?.provider === "string" && (surface.surface === "chat" || surface.surface === "terminal")) {
      draft.surfacePick = { provider: surface.provider as AgentId, surface: surface.surface };
    }
    return draft;
  } catch {
    return null;
  }
}

/** 各块状态分别写自己负责的字段，避免输入区与表单的保存 effect 互相覆盖。 */
export function saveStoredNewSessionDraft(patch: Partial<NewSessionDraft>): boolean {
  try {
    const next = { ...(loadStoredNewSessionDraft() ?? emptyNewSessionDraft()), ...patch };
    localStorage.setItem(NEW_SESSION_DRAFT_KEY, JSON.stringify(next));
    return true;
  } catch {
    window.dispatchEvent(new Event("draft-save-error"));
    return false;
  }
}

export function clearStoredNewSessionDraft(): void {
  try { localStorage.removeItem(NEW_SESSION_DRAFT_KEY); } catch { /* 存储失败不影响启动 */ }
}

export function promptWithAttachments(prompt: string, attachments: Attachment[], instruction: (files: string) => string, mention = false): string {
  if (!attachments.length) return prompt;
  // @提及是提交时的原生附加(claude 实测,由插件按版本声明 attachment_mention)。
  // 三个硬性例外整条退回指令文本,保持单一注入形态:
  // - 路径含空白:提及解析在空白处截断(claude 实测),后半截变成正文;
  // - 图片:@提及不会作为图像块附加(claude -p 实测,模型明说看不到),指令文本反而
  //   能引导 agent 用自己的读图工具打开。
  // - 没有正文:opencode 的 @ 补全框在「@路径」收尾时吃掉回车(补空格也不收,实测 1.19.2),
  //   消息就卡在输入框里。只剩附件时指令文本对谁都成立。
  if (mention && prompt.trim() && attachments.every((file) => !file.image && !/\s/.test(file.path))) {
    return `${attachments.map((file) => `@${file.path}`).join(" ")} ${prompt.trim()}`;
  }
  // 指令文案随界面语言（i18n），不能硬编码中文——英文界面会把中文指令发给 agent。
  const directive = instruction(attachments.map((file) => `- ${file.path}`).join("\n"));
  return prompt.trim() ? `${prompt.trim()}\n\n${directive}` : directive;
}

/// ArrayBuffer → base64。btoa 只吃字符串且实参展开有调用栈上限，分块拼接。
export function base64OfBuffer(buffer: ArrayBuffer): string {
  const bytes = new Uint8Array(buffer);
  let binary = "";
  const CHUNK = 0x8000;
  for (let i = 0; i < bytes.length; i += CHUNK) {
    binary += String.fromCharCode(...bytes.subarray(i, i + CHUNK));
  }
  return btoa(binary);
}
