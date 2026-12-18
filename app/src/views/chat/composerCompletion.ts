/**
 * composer 的两套输入补全（从 ChatWindow.tsx 原样抽出，行为不变）：
 * - useAtFileCompletion：`@` 文件补全（目录浏览 + 全局模糊两种模式）；
 * - useSlashCompletion：`/xx` 斜杠命令补全。
 * 这里只封状态、取数与插入逻辑；终端会话输入框的键盘交互与菜单渲染在
 * features/composer（useComposerCompletion、SlashMenu、AtMenu）。
 */
import {
  useEffect,
  useRef,
  useState,
  type Dispatch,
  type RefObject,
  type SetStateAction,
} from "react";
import { fileMentionCandidates, listDirEntries, searchProjectFiles } from "../../api";
import { pushEscLayer } from "../../escLayers";
import { remoteUi } from "../../remoteMode";
import { NO_SESSION_SCOPE, useSessionState, type SessionScope } from "./sessionScope";

/** 光标前的 @token(无空白)。全角 ＠ 一并触发(中文输入法下 Shift+2 常打出全角)。 */
export function detectAtToken(value: string, caret: number): string | null {
  const before = value.slice(0, caret);
  const match = /(^|\s)[@＠]([^\s@＠]*)$/.exec(before);
  return match ? match[2] : null;
}

/** `@` 文件补全:光标前的 @token(无空白)触发,查 search_project_files 的名称命中,
 *  选中把 token 替换为 @相对路径。含空白的路径剔除——claude 的提及解析在空白处截断,
 *  后半截会变成正文(与 promptWithAttachments 的 mention 门槛同一条实测结论)。 */
export function useAtFileCompletion({ cwd, prompt, setPrompt, promptInputRef, scope = NO_SESSION_SCOPE }: {
  cwd: string | null;
  prompt: string;
  setPrompt: Dispatch<SetStateAction<string>>;
  promptInputRef: RefObject<HTMLTextAreaElement>;
  /** 会话级状态的归零登记处：@ 补全的查询与候选换会话即清。 */
  scope?: SessionScope;
}) {
  const [atQuery, setAtQuery] = useSessionState<string | null>(scope, null);
  const [atFiles, setAtFiles] = useSessionState<string[]>(scope, () => []);
  const [atIndex, setAtIndex] = useState(0);
  const atSeqRef = useRef(0);
  const atActive = atFiles.length ? Math.min(atIndex, atFiles.length - 1) : -1;
  useEffect(() => {
    if (atQuery === null || !cwd) { setAtFiles([]); return; }
    const seq = ++atSeqRef.current;
    // 两种模式:
    // - 目录浏览:`@` 一打出立即列 cwd 顶层(Claude Code 惯例——不是打满 2 个字符才有
    //   反应);token 含 `/` 时列对应子目录,末段做前缀过滤。目录带 `/` 后缀,可下钻。
    // - 全局模糊:纯文件名片段(≥2 字符、不含 `/`)走 search_project_files 的名称命中,
    //   跨目录直达(后端对 <2 字节直接回空,单字符噪声太大)。
    const slash = atQuery.lastIndexOf("/");
    const dirPart = slash >= 0 ? atQuery.slice(0, slash) : "";
    const leaf = slash >= 0 ? atQuery.slice(slash + 1) : atQuery;
    const browse = slash >= 0 || leaf.length < 2;
    const timer = window.setTimeout(() => {
      const apply = (list: string[]) => {
        if (atSeqRef.current !== seq) return;
        setAtFiles(list.slice(0, 8));
        setAtIndex(0);
      };
      // 远程:list_dir_entries / search_project_files 是 /rpc 拒绝项(前者能列任意目录,
      // 后者带回文件内容)。手机走只回名字的 file_mention_candidates,浏览/搜索的分法在后端
      // 按同一规则做(2026-11-04 用户决定放行)。
      if (remoteUi()) {
        fileMentionCandidates(cwd, atQuery).then(apply).catch(() => {});
      } else if (browse) {
        listDirEntries(cwd, dirPart)
          .then((entries) => apply(entries
            .filter((entry) => !/\s/.test(entry.relPath)
              && (leaf === "" || entry.name.toLowerCase().startsWith(leaf.toLowerCase())))
            .map((entry) => entry.relPath + (entry.isDir ? "/" : ""))))
          .catch(() => {});
      } else {
        searchProjectFiles(cwd, atQuery)
          .then((result) => apply(result.files
            .filter((file) => !file.isDir && file.nameMatch && !/\s/.test(file.relPath))
            .map((file) => file.relPath)))
          .catch(() => {});
      }
    }, browse ? 80 : 200);
    return () => window.clearTimeout(timer);
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 会话级状态（sessionScope 的 useSessionState / useSessionRef）的 setter 与 ref 引用稳定，依赖同原来
  }, [atQuery, cwd]);
  // 输入框清空(发送成功/切会话)时收起补全。
  useEffect(() => {
    if (!prompt) { setAtQuery(null); setAtFiles([]); }
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 会话级状态（sessionScope 的 useSessionState / useSessionRef）的 setter 与 ref 引用稳定，依赖同原来
  }, [prompt]);
  const pickAtFile = (rel: string) => {
    const el = promptInputRef.current;
    const caret = el?.selectionStart ?? prompt.length;
    const before = prompt.slice(0, caret);
    const match = /(^|\s)[@＠]([^\s@＠]*)$/.exec(before);
    if (!match) { setAtQuery(null); setAtFiles([]); return; }
    const start = caret - match[2].length - 1;
    // 目录(`/` 结尾):插入后**不关菜单**,token 更新为该目录继续下钻;文件:补空格收尾。
    const isDir = rel.endsWith("/");
    const next = prompt.slice(0, start) + "@" + rel + (isDir ? "" : " ") + prompt.slice(caret);
    setPrompt(next);
    setAtQuery(isDir ? rel : null);
    if (!isDir) setAtFiles([]);
    requestAnimationFrame(() => {
      const pos = start + 1 + rel.length + (isDir ? 0 : 1);
      promptInputRef.current?.setSelectionRange(pos, pos);
      promptInputRef.current?.focus();
    });
  };
  return { atQuery, setAtQuery, atFiles, setAtFiles, atActive, setAtIndex, pickAtFile };
}

/** 斜杠补全候选：prompt 是单个 `/token`（无空白）时给子串匹配（大小写不敏感），
 *  前缀命中排在一般子串命中前面；已完整敲出的命令不再占位。对话界面里 Codex 的技能用 `$` 起头，
 *  `$token` 只在以 `$` 起头的候选里找。 */
export function slashMatchesFor<C extends { name: string }>(commands: C[] | undefined, prompt: string): C[] {
  const trigger = prompt.charAt(0);
  if ((trigger !== "/" && trigger !== "$") || /\s/.test(prompt)) return [];
  const query = prompt.slice(1).toLowerCase();
  const rank = (command: C) => (command.name.slice(1).toLowerCase().startsWith(query) ? 0 : 1);
  return (commands ?? [])
    .filter((command) => command.name.startsWith(trigger) && command.name !== prompt
      && command.name.slice(1).toLowerCase().includes(query))
    .sort((a, b) => rank(a) - rank(b));
}

/** 参数提示：prompt 已是 `/cmd 参数…` 形态且 `/cmd` 精确命中时返回该命令。
 *  带参数后补全菜单收起（没有候选可选），改用一行提示告诉用户正在给哪条命令填参数。 */
export function slashArgCommand<C extends { name: string }>(commands: C[] | undefined, prompt: string): C | null {
  const match = /^([/$]\S+)\s/.exec(prompt);
  if (!match) return null;
  return (commands ?? []).find((command) => command.name === match[1]) ?? null;
}

/** "/xx" 且尚未输入空格时给补全候选；带上参数后收成一行参数提示（slashArgHint）。
 *  键盘交互：默认高亮第一项，↑↓ 移动，Enter/Tab 选中写入（不是发送），Esc 收起本次
 *  （dismissed 期间不再弹出，继续输入即恢复）。高亮随每次输入重置回第一项。 */
export function useSlashCompletion<C extends { name: string; kind?: string | null }>(
  prompt: string,
  commands: C[] | undefined,
  /** 换一种匹配（对话界面会话按名字和说明搜、分组限条数）。拿到的是 `/xx` 这段输入，已排除带空格的。 */
  match?: (query: string) => C[],
  /** 会话级状态的归零登记处：高亮项与「本次已收起」换会话即清。 */
  scope: SessionScope = NO_SESSION_SCOPE,
) {
  const [slashIndex, setSlashIndex] = useSessionState(scope, 0);
  const [slashDismissed, setSlashDismissed] = useSessionState(scope, false);
  const slashMenuRef = useRef<HTMLDivElement>(null);
  const triggered = (prompt.charAt(0) === "/" || prompt.charAt(0) === "$") && !/\s/.test(prompt);
  const matched = !slashDismissed && match && triggered ? match(prompt) : [];
  const skillFirst = matched.some((command) => command.name === prompt && command.kind === "skill");
  const slashMatches = slashDismissed
    ? []
    : match
      // 换了匹配的（对话界面会话）保留和输入完全相同的那条并排在最前，回车直接发它。
      ? triggered ? matched.sort((left, right) => {
        const exact = Number(right.name === prompt) - Number(left.name === prompt);
        if (exact) return exact;
        return (Number(left.kind === "skill") - Number(right.kind === "skill")) * (skillFirst ? -1 : 1);
      }) : []
      : slashMatchesFor(commands, prompt);
  const slashArgHint = slashDismissed ? null : slashArgCommand(commands, prompt);
  // 候选变少时高亮可能越界（如退格删字后），钳回最后一项；无候选时无高亮。
  const slashActive = slashMatches.length ? Math.min(slashIndex, slashMatches.length - 1) : -1;
  // 补全菜单开着 = 一个 Esc 消费层（textarea 的 onKeyDown 会用 Esc 收起它）。
  const slashOpen = slashMatches.length > 0;
  useEffect(() => {
    if (!slashOpen) return;
    return pushEscLayer();
  }, [slashOpen]);
  // 键盘把高亮移出可视区时滚回来（菜单限高、内部滚动）。jsdom 没有 scrollIntoView，判一下再调。
  useEffect(() => {
    const selected = slashMenuRef.current?.querySelector('[aria-selected="true"]');
    if (typeof selected?.scrollIntoView === "function") selected.scrollIntoView({ block: "nearest" });
  }, [slashActive]);
  return { slashIndex, setSlashIndex, slashDismissed, setSlashDismissed, slashMenuRef, slashMatches, slashActive, slashArgHint };
}
