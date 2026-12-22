import { useContext, useEffect, useRef, useState, type KeyboardEvent, type MouseEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { revealTerminalPath } from "../../api";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { Icon } from "../../icons/Icon";
import { icExternal, icFolderOpen } from "../../icons/glyphs";
import { icCopy, icFile, icImage } from "../../icons/glyphs.chat";
import { remoteUi } from "../../remoteMode";
import { ContextMenu, type ContextMenuItem } from "../ContextMenu";
import { markPathMissing, usePathExists } from "../pathLinks";
import { ChatCwdContext } from "./chatCwd";
import { copyPlainText } from "./clipboard";
import { previewAsImage } from "./filePreview";
import { LinkIcon } from "./LinkIcon";
import { absolutePath, isAbsolute, RevealFileContext, type RevealFile } from "./panelReveal";

type TargetProps = {
  path: string;
  line?: number | null;
  appearance?: "markdown" | "code" | "tool" | "attachment";
  children: ReactNode;
};

type LinkProps = TargetProps & { reveal: RevealFile | null; cwd: string };

function plain({ appearance, children }: TargetProps) {
  return appearance === "code" ? <code>{children}</code> : <>{children}</>;
}

/** 桌面先查路径存在性。手机没有这个宿主命令，只让会话文件树中的路径可点，点后由后端校验权限。 */
export function FileTarget(props: TargetProps) {
  const reveal = useContext(RevealFileContext);
  const cwd = useContext(ChatCwdContext);
  // 历史附件始终保留卡片，不为每条历史消息探测磁盘。手机不提供主机上的附件操作。
  if (props.appearance === "attachment") return remoteUi()
    ? <div className="chat-user-file">{props.children}</div>
    : <FileLink {...props} reveal={reveal} cwd="" />;
  const absolute = isAbsolute(props.path);
  if (!props.path || (!absolute && !cwd)) return plain(props);
  const link = { ...props, reveal, cwd: absolute ? "" : cwd! };
  if (remoteUi()) return reveal?.inPanel(props.path) ? <FileLink {...link} /> : plain(props);
  // 不在会话中渲染的行内代码仍可直接在电脑上定位。
  if (!reveal && props.appearance !== "code") return plain(props);
  return <CheckedFileTarget {...link} />;
}

function CheckedFileTarget(props: LinkProps) {
  const exists = usePathExists(props.cwd, props.path);
  return exists === true ? <FileLink {...props} /> : plain(props);
}

function FileLink({ reveal, cwd, path, line = null, appearance = "tool", children }: LinkProps) {
  const t = useT();
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const ref = useRef<HTMLElement | null>(null);
  const showInFolder = () => {
    if (reveal?.showInFolder) return void reveal.showInFolder(path);
    void revealTerminalPath(cwd, path).then(() => setFailed(null), (error) => {
      if (String(error) === "路径不存在") markPathMissing(cwd, path);
      else setFailed(formatBackendError(error, t.locale));
    });
  };
  const open = () => {
    setFailed(null);
    if (reveal) void reveal.open(path, line);
    else if (!remoteUi()) showInFolder();
  };
  const activate = (event: MouseEvent | KeyboardEvent) => {
    // 工具行在 summary 里，打开路径时不要同时展开这行。拖选文字松手不算点击。
    event.preventDefault();
    event.stopPropagation();
    if (event.type === "click" && window.getSelection()?.toString()) return;
    open();
  };
  const tip = remoteUi() ? (previewAsImage(path, line) ? t.chat.sentImageOpen : t.chat.previewFile)
    : reveal ? t.chat.scmOpenFile : t.chat.codeRevealPath;
  // 不给本地路径挂 href，避免中键或 Ctrl+点击让 webview 导航离开对话。
  const card = appearance === "attachment";
  const Tag = card ? "button" : appearance === "code" ? "code" : "a";
  const classes = { code: "chat-md-link-code", markdown: "chat-md-file-link", tool: "chat-file-link", attachment: "chat-user-file" };
  return (
    <>
      <Tag
        ref={(node: HTMLElement | null) => { ref.current = node; }}
        className={classes[appearance]}
        type={card ? "button" : undefined}
        role={card ? undefined : "link"}
        tabIndex={0}
        data-tip={tip}
        aria-description={card ? tip : tip + " " + path}
        onClick={activate}
        onKeyDown={(event) => {
          if (event.key === "Enter" || event.key === " ") activate(event);
        }}
        onContextMenu={(event) => {
          event.preventDefault();
          event.stopPropagation();
          const rect = event.currentTarget.getBoundingClientRect();
          setMenu(event.clientX || event.clientY ? { x: event.clientX, y: event.clientY } : { x: rect.left, y: rect.bottom });
        }}
      >{(appearance === "code" || appearance === "markdown") && <LinkIcon path={path} />}{children}</Tag>
      {menu && createPortal(
        <FileLinkMenu key={path} {...menu} path={path} reveal={reveal} image={previewAsImage(path, line)}
          onClose={() => setMenu(null)} onOpen={() => void reveal?.open(path, line, "preview")} onShow={showInFolder}
          onCopy={() => void copyPlainText(/^~[\\/]/.test(path) ? path : absolutePath(path, cwd)).then((ok) => setFailed(ok ? null : t.chat.copyFailed))} />,
        document.body,
      )}
      {failed && (
        <span className="chat-md-link-error">
          <span role="status">{failed}</span>
          <button type="button" className="chat-md-link-error-close" aria-label={t.chat.close} data-tip={t.chat.close}
            onClick={() => { setFailed(null); ref.current?.focus(); }}>×</button>
        </span>
      )}
    </>
  );
}

/** 右键时才检查内容。不可预览的文件保留复制和定位，菜单不会直接运行程序。 */
function FileLinkMenu({ path, image, reveal, x, y, onClose, onCopy, onShow, onOpen }: {
  path: string; image: boolean; reveal: RevealFile | null; x: number; y: number;
  onClose: () => void; onCopy: () => void; onShow: () => void; onOpen: () => void;
}) {
  const t = useT();
  const [supported, setSupported] = useState(remoteUi);
  useEffect(() => {
    if (!reveal?.canPreview) return;
    let alive = true;
    void reveal.canPreview(path).then((ok) => { if (alive) setSupported(ok); });
    return () => { alive = false; };
  }, [reveal, path]);
  const items: ContextMenuItem[] = [
    { key: "copy", label: t.chat.diffCopyPath, icon: <Icon glyph={icCopy} size={14} />, onSelect: onCopy },
  ];
  if (!remoteUi()) {
    if (reveal?.canPreview) items.push({
      key: "locate", label: t.chat.showInMeowo, icon: <Icon glyph={icFolderOpen} size={14} />,
      onSelect: () => void reveal.open(path, null, "locate"),
    });
    items.push({ key: "show", label: t.chat.showInSystemFiles, icon: <Icon glyph={icExternal} size={14} />, onSelect: onShow });
  }
  if (supported) items.push({ key: "preview", label: t.chat.previewFile, icon: <Icon glyph={image ? icImage : icFile} size={14} />, onSelect: onOpen });
  return <ContextMenu x={x} y={y} items={items} onClose={onClose} />;
}
