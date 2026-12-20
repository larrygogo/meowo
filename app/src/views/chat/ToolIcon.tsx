import { delegationTool } from "../../features/delegation/toolLabel";
import { createContext } from "react";
import { useT } from "../../i18n";
import type { Dict } from "../../i18n/zh";
import type { ToolKind } from "../../generated/contracts/ToolKind";
import { Icon } from "../../icons/Icon";
import { icGlobe, icPencil, icSearch, icTerminal } from "../../icons/glyphs";
import { icAgents, icFile, icImage, icList, icPlug } from "../../icons/glyphs.chat";

/// 工具的语义类别。它由后端各家插件按自己的工具名表给出（ChatItem 的 `kind`），这里只消费：
/// 前端不看工具名去猜类别。此前按名字子串猜，规则是照 Claude 的命名调的，当时 gemini 的
/// read_file / replace 全落进「其他」，Codex 的 wait_agent 因为含 agent 被当成子任务。
/// 有扫描测试（toolKindSource.test.ts）拦着，别把按名字判断的写法加回来。
export type { ToolKind };

const KIND_GLYPH: Partial<Record<ToolKind, typeof icSearch>> = {
  search: icSearch,
  read: icFile,
  write: icPencil,
  edit: icPencil,
  web: icGlobe,
  // 子任务与待办用它们在别处已有的图标（子任务块、标题栏进度）：此前落到终端图标，
  // 一行「待办」顶着 >_，和上下的命令行分不开（2026-11-14 截图自验）。
  agent: icAgents,
  todo: icList,
  image: icImage,
};

/// 归不进类别（other）的工具里，Meowo 自己的 MCP 工具按工具段精确取图标：浏览器工具是网页，截图是图片。
/// 与 toolOtherNames 同一种「按原名精确查表」，不按子串猜类别、不看是哪家 Provider（五家的 Meowo 工具名
/// 后端已统一成 mcp__meowo__<工具>，Kimi 是不带前缀的工具段，两种都命中同一个键）。
const OTHER_GLYPH: Record<string, typeof icSearch> = {
  send_image: icImage,
  browser_screenshot: icImage,
  browser_open: icGlobe,
  browser_navigate: icGlobe,
  browser_snapshot: icGlobe,
  browser_click: icGlobe,
  browser_type: icGlobe,
  browser_press: icGlobe,
  browser_scroll: icGlobe,
  browser_select: icGlobe,
  browser_back: icGlobe,
  browser_forward: icGlobe,
  browser_reload: icGlobe,
  browser_close: icGlobe,
  browser_evaluate: icGlobe,
  browser_wait_for: icGlobe,
  browser_emulate: icGlobe,
};

/// 工具行图标：先看类别；未归类的再看收录表；回执里带图（任何 MCP 截图工具）用图片图标；
/// 其余 MCP 工具是插头（原先落到终端图标，一行调外部服务顶着 >_，和命令行分不开）；剩下的才是终端。
export function toolGlyph(kind: ToolKind, name: string, hasImage: boolean): typeof icSearch {
  const byKind = KIND_GLYPH[kind];
  if (byKind) return byKind;
  if (kind === "other") {
    const mcp = /^mcp__.+?__(.+)$/.exec(name);
    const listed = OTHER_GLYPH[mcp?.[1] ?? name];
    if (listed) return listed;
    if (hasImage) return icImage;
    if (mcp) return icPlug;
  }
  return icTerminal;
}

/// 折叠摘要的计数类别：在工具类别之外，从「其他」里再分出浏览器与集成，各自成句。
export type ToolTally = ToolKind | "browser" | "mcp";

/// 未归类的工具里，Meowo 自己的浏览器工具算「浏览器」，第三方 MCP 工具算「集成」；其余照工具类别。
/// Meowo 自己的其它 MCP 工具（通知、发图、表单）是本应用的功能，不算外部集成，仍归「其他」。
/// 同 toolGlyph 按原名精确查表，不按子串猜类别。
export function toolTally(kind: ToolKind, name: string): ToolTally {
  if (kind !== "other") return kind;
  const mcp = /^mcp__(.+?)__(.+)$/.exec(name);
  const segment = mcp?.[2] ?? name;
  // 网页截图换了图片图标，但仍是面板浏览器的一步：按名字前缀归「浏览器」，不落进「其他」。
  if (OTHER_GLYPH[segment] === icGlobe || segment.startsWith("browser_")) return "browser";
  if (delegationTool(name)) return kind;
  if (mcp && mcp[1] !== "meowo") return "mcp";
  return kind;
}

/// 按工具类别分图标：搜索 / 读文件 / 改文件 / 网络 / 子任务 / 待办 / 图片，其余用终端图标。
/// 一组操作若全是同一个 `>_`，用户在展开列表里无法一眼区分做了什么（网页截图曾顶着 >_，2026-11-21 做空）。
/// 形状走共用注册表、线宽由 Icon 统一：放大镜曾是填充轮廓（内外两圈），与笔/文件并排时明显发粗。
export function ToolIcon({ kind, name = "", hasImage = false, glyph }: { kind: ToolKind; name?: string; hasImage?: boolean; glyph?: typeof icSearch }) {
  return (
    <span className="chat-tool-icon" data-kind={kind}>
      <Icon glyph={glyph ?? toolGlyph(kind, name, hasImage)} size={16} />
    </span>
  );
}

/// 工具行的简短动作名（对齐 Kimi 的 tools.label.*）：运行/读取/写入/编辑…
/// 未归类的工具没有动作名，显示它自己的名字（收录过的给译名，MCP 工具拆成「服务 · 工具」）。
export function toolShortName(name: string, kind: ToolKind, t: ReturnType<typeof useT>): string {
  if (kind === "other") {
    const task = delegationTool(name);
    if (task) return t.delegation.tools[task];
    // MCP 工具原名是 `mcp__<服务>__<工具>`，双下划线读着像乱码（本机近两周出现数百次）。
    // 收录过的工具段（Meowo 自己的浏览器工具等）给译名，不认得的拆成「服务 · 工具」。
    const mcp = /^mcp__(.+?)__(.+)$/.exec(name);
    if (mcp) return t.chat.toolOtherNames[mcp[2]] ?? `${mcp[1]} · ${mcp[2]}`;
    return t.chat.toolOtherNames[name] ?? name;
  }
  return t.chat.toolShortNames[kind] ?? name;
}

/// 工具类别的完整叫法（「运行终端」「读取文件」…），给读屏用的隐藏标签。
/// 未归类的工具回落成它自己的名字，比编一个错译好。
export function toolKindLabel(name: string, kind: ToolKind, t: Dict): string {
  switch (kind) {
    case "run": return t.chat.runTerminal;
    case "read": return t.chat.readFile;
    // Write 与 Edit 分开叫：终端里就是两个词，「写入 225 行」挂在「编辑文件」下面读着别扭。
    case "write": return t.chat.writeFile;
    case "edit": return t.chat.editFile;
    case "search": return t.chat.searchFiles;
    case "web": return t.chat.fetchWeb;
    case "todo": return t.chat.updateTodos;
    case "agent": return t.chat.runAgent;
    default: return toolShortName(name, kind, t);
  }
}

/// 这一行的回执里有没有图片引用行。ToolActivity 把引用行从回执里抽走后才交给各渲染器，外壳看不到原文，由它告诉外壳。
export const ToolHasImageContext = createContext(false);
