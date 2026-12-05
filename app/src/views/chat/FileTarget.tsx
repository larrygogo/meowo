import { useContext, type KeyboardEvent, type MouseEvent, type ReactNode } from "react";
import { useT } from "../../i18n";
import { usePathExists } from "../pathLinks";
import { ChatCwdContext } from "./chatCwd";
import { isAbsolute, RevealFileContext, type RevealFile } from "./panelReveal";

/**
 * 对话里提到的一个本地文件（回复里的链接、读取/搜索行上的路径）：存在就做成可点的，点了在右侧面板打开，
 * 有行号就定位到那一行（panelReveal.ts 的 RevealFileContext）。
 *
 * 不可点、照原样显示的情况：手机远程页（没有右侧面板，不提供 RevealFileContext）、相对路径却不知道会话目录、
 * 文件不存在或还没问到（同行内代码路径，先问在不在，见 pathLinks.ts）。
 *
 * 工具行整行是展开/收起的按钮：点路径只打开文件，不顺带开合这一行。
 */
export function FileTarget({ path, line = null, className = "chat-file-link", children }: {
  path: string;
  line?: number | null;
  className?: string;
  children: ReactNode;
}) {
  const reveal = useContext(RevealFileContext);
  const cwd = useContext(ChatCwdContext);
  const absolute = isAbsolute(path);
  if (!reveal || !path || (!absolute && !cwd)) return <>{children}</>;
  // 绝对路径不挂会话目录查，和行内代码的绝对路径共用同一份存在性答案。
  return <CheckedFileTarget reveal={reveal} cwd={absolute ? "" : cwd!} path={path} line={line} className={className}>{children}</CheckedFileTarget>;
}

function CheckedFileTarget({ reveal, cwd, path, line, className, children }: {
  reveal: RevealFile;
  cwd: string;
  path: string;
  line: number | null;
  className: string;
  children: ReactNode;
}) {
  const t = useT();
  const exists = usePathExists(cwd, path);
  if (exists !== true) return <>{children}</>;
  const open = (event: MouseEvent | KeyboardEvent) => {
    // 在 <summary> 里：拦下默认的展开/收起，只打开文件。
    event.preventDefault();
    event.stopPropagation();
    // 拖选这段文字（想复制）松手时也会触发 click：有选区就当是在选字，不打开。
    if (event.type === "click" && window.getSelection()?.toString()) return;
    reveal.open(path, line);
  };
  const tip = reveal.inPanel(path) ? t.chat.revealOpenInFiles : t.chat.codeRevealPath;
  // 不用带 href 的 <a>：中键或 Ctrl+点击会让 webview 自己去导航这个相对地址，窗口没有地址栏，回不来。
  return (
    <a
      className={className}
      role="link"
      tabIndex={0}
      data-tip={tip}
      aria-label={`${tip} ${path}`}
      onClick={open}
      onKeyDown={(event) => {
        if (event.key === "Enter" || event.key === " ") open(event);
      }}
    >{children}</a>
  );
}
