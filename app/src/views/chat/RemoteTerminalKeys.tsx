import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { fitRemoteTerminal, managedTerminalPainted, managedTerminalScreen, savePastedAttachment, writeManagedTerminal } from "../../api";
import { useT } from "../../i18n";
import { busyProps } from "../../busyButton";
import { formatBackendError } from "../../i18n/errors";
import { type Attachment, attachmentOf, base64OfBuffer, promptWithAttachments } from "./drafts";
import { prepareUploadQueued, UploadPrepareError } from "./prepareUpload";
import { terminalTheme } from "../terminalTheme";

/// 手机上的终端画面 + 按键 + 输入框。两处用：CLI 会话的整页（RemoteCliView，`full`），以及审批/提问
/// 认不出来时卡片里的兜底小窗。
///
/// 为什么需要兜底小窗：审批/提问卡依赖 broker 题面或屏幕识别，两者都落空时，桌面端还能「去终端处理」，
/// 手机上没有终端视图，此前只能写一句「请在桌面端作答」——人在手机上远程，这句话等于死路（用户实拍反馈）。
/// 画面取自后端的终端仿真（managed_terminal_screen），按键走 write_managed_terminal。
const KEYS: { label: string; data: string; aria?: string }[] = [
  { label: "↑", data: "\x1b[A" },
  { label: "↓", data: "\x1b[B" },
  { label: "←", data: "\x1b[D" },
  { label: "→", data: "\x1b[C" },
  { label: "Esc", data: "\x1b" },
  { label: "Tab", data: "\t" },
  // Shift+Tab：Claude、Codex 切模式用它（终端状态行就写着 shift+tab to cycle），手机键盘打不出来。
  { label: "⇧Tab", data: "\x1b[Z" },
  // Ctrl+C：打断正在跑的这一轮、清掉输入框，手机键盘同样打不出来。
  { label: "^C", data: "\x03", aria: "Ctrl+C" },
  { label: "1", data: "1" },
  { label: "2", data: "2" },
  { label: "3", data: "3" },
  // 退格：发图没贴完时终端输入框里留着残图占位（claude `[Image #1]`、kimi `[image #1 (W×H)]`，整块一删），
  // Meowo 认不出那个输入框就清不了，手机上得能自己删掉（第三轮验收 13）。
  { label: "⌫", data: "\x7f" },
];

/** 画面轮询间隔：按键后的回显要跟得上手指，又不至于把远程桥打满。 */
const SCREEN_POLL_MS = 900;
/** 整页画面续占终端尺寸的间隔，要比后端的占用时长（15 秒）短得多。 */
const FIT_RENEW_MS = 5000;
/** 终端最少排多少列：再窄 CLI 自己的界面就挤坏了，宁可横向滚动。 */
const MIN_COLS = 40;

type Cell = { width: number; height: number };

/// 量出画面框能放下多少列、多少行。有 xterm 时用它实际排出的字格（`cell`），没有时按 CSS 字体估：
/// xterm 的行高是按字形高度乘系数，比 CSS 行高大，照 CSS 估的行数会让底部几行被裁掉（截图实测）。
function measureGrid(el: HTMLElement, cell: Cell | null): { cols: number; rows: number } | null {
  const style = getComputedStyle(el);
  let charW = cell?.width ?? 0;
  let lineH = cell?.height ?? 0;
  if (!charW || !lineH) {
    const ctx = document.createElement("canvas").getContext("2d");
    if (!ctx) return null;
    ctx.font = `${style.fontSize} ${style.fontFamily}`;
    charW = ctx.measureText("MMMMMMMMMM").width / 10;
    lineH = parseFloat(style.lineHeight) || parseFloat(style.fontSize) * 1.45;
  }
  const width = el.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
  const height = el.clientHeight - parseFloat(style.paddingTop) - parseFloat(style.paddingBottom);
  if (!charW || width <= 0 || height <= 0) return null;
  return { cols: Math.max(MIN_COLS, Math.floor(width / charW)), rows: Math.max(10, Math.floor(height / lineH)) };
}

/** 只读画面用到的那点 xterm 能力。 */
type XtermLike = {
  cols: number; rows: number; resize(cols: number, rows: number): void; write(data: string): void; dispose(): void;
  _core?: { _renderService?: { dimensions?: { css?: { cell?: Cell } } } };
};

/** xterm 实际排出的字格尺寸（CSS 像素）。没有公开接口，读的是渲染层的内部字段；读不到就按 CSS 估。 */
function cellOf(term: XtermLike): Cell | null {
  const cell = term._core?._renderService?.dimensions?.css?.cell;
  return cell && cell.width > 0 && cell.height > 0 ? cell : null;
}

/// 建一个只读的 xterm 画整屏。键盘输入不走它：iOS 上 xterm 的隐藏输入框弹键盘、选字都很别扭，
/// 打字走下面的输入框和按键。按需加载，卡片里的兜底小窗用不到。不开 WebGL：手机上按 dpr=1
/// 建画布会巨字且只见左边三分之一（xterm-webgl-dpr-canvas-bug）。字号、字体与画面框的 CSS 一致。
async function createScreenTerminal(host: HTMLElement): Promise<XtermLike | null> {
  try {
    const [{ Terminal }] = await Promise.all([import("@xterm/xterm"), import("@xterm/xterm/css/xterm.css")]);
    const style = getComputedStyle(host.parentElement ?? host);
    const fontSize = parseFloat(style.fontSize) || 12;
    const term = new Terminal({
      disableStdin: true,
      cursorBlink: false,
      scrollback: 0,
      fontSize,
      fontFamily: style.fontFamily,
      theme: terminalTheme(),
      allowProposedApi: false,
    });
    term.open(host);
    return term as unknown as XtermLike;
  } catch {
    return null;
  }
}

/** `full`：CLI 会话的整页画面（RemoteCliView），画面占满剩余高度、新内容出来时贴底。默认是卡片里的兜底小窗。 */
export function RemoteTerminalKeys({ sessionId, full = false }: { sessionId: number; full?: boolean }) {
  const t = useT();
  const [lines, setLines] = useState<string[] | null>(null);
  const [text, setText] = useState("");
  const [attachments, setAttachments] = useState<Attachment[]>([]);
  const [uploading, setUploading] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const screenRef = useRef<HTMLElement>(null);
  const xtermHostRef = useRef<HTMLDivElement>(null);
  const fileRef = useRef<HTMLInputElement>(null);
  /** 整页画面交给 xterm 画（带颜色）；后端给不出带样式的整屏时退回纯文字。 */
  const [painting, setPainting] = useState(false);
  /** xterm 量出的字格；建好 xterm 后按它重新算一次尺寸（refitRef）。 */
  const cellRef = useRef<Cell | null>(null);
  const refitRef = useRef<(() => void) | null>(null);

  useEffect(() => {
    let cancelled = false;
    let timer = 0;
    let term: XtermLike | null = null;
    let lastData = "";
    // 整页取带颜色的整屏写进只读的 xterm：只取文字，CLI 的配色、粗体、暗色提示全丢，整屏一个颜色
    // （2026-12-04 用户问「我们做的这个终端有颜色吗」）。手机收不到实时输出，所以每拍取整屏、
    // 先清屏再画，变了才写。卡片里的兜底小窗照旧只取文字，省流量。
    const paint = async (): Promise<boolean> => {
      const frame = await managedTerminalPainted(sessionId);
      const host = xtermHostRef.current;
      if (!frame || !frame.cols || !frame.rows || !host || cancelled) return false;
      if (!term) {
        term = await createScreenTerminal(host);
        if (!term || cancelled) { term?.dispose(); term = null; return false; }
        cellRef.current = cellOf(term);
        refitRef.current?.();
      }
      if (term.cols !== frame.cols || term.rows !== frame.rows) {
        term.resize(frame.cols, frame.rows);
        lastData = "";
      }
      if (frame.data !== lastData) {
        lastData = frame.data;
        term.write(frame.data);
      }
      return true;
    };
    const readText = () => managedTerminalScreen(sessionId).then((screen) => {
      if (cancelled) return;
      setPainting(false);
      setLines(screen);
    });
    const tick = () => {
      const work: Promise<void> = full
        ? paint().catch(() => false).then((painted) => {
          if (!painted) return readText();
          if (!cancelled) setPainting(true);
        })
        : readText();
      void work
        .catch(() => {})
        .finally(() => { if (!cancelled) timer = window.setTimeout(tick, SCREEN_POLL_MS); });
    };
    tick();
    return () => { cancelled = true; window.clearTimeout(timer); term?.dispose(); cellRef.current = null; };
  }, [sessionId, full]);

  // 整页时让终端按手机屏幕的宽度排版（后端 fit_remote_terminal）。终端原本按电脑窗口排（一百多列），
  // 当文字放进手机屏幕每行都折成几行，横线和输入框全乱（2026-12-04 用户真机截图）。页面藏到后台或
  // 离开时放开，电脑那边恢复原来的尺寸。
  useLayoutEffect(() => {
    const el = screenRef.current;
    if (!full || !el) return;
    let last = "";
    const fit = (force = false) => {
      if (document.visibilityState !== "visible") return;
      const grid = measureGrid(el, cellRef.current);
      if (!grid) return;
      const key = `${grid.cols}x${grid.rows}`;
      if (!force && key === last) return;
      last = key;
      void fitRemoteTerminal(sessionId, grid.cols, grid.rows).catch(() => { last = ""; });
    };
    const release = () => void fitRemoteTerminal(sessionId, 0, 0).catch(() => {});
    fit(true);
    refitRef.current = () => fit(true);
    // 横竖屏切换、键盘弹起都会改画面框大小。老 WebView（和测试环境）没有 ResizeObserver 时只靠定时续占。
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(() => fit());
    observer?.observe(el);
    const renew = window.setInterval(() => fit(true), FIT_RENEW_MS);
    const onVisibility = () => (document.visibilityState === "visible" ? fit(true) : release());
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      refitRef.current = null;
      observer?.disconnect();
      window.clearInterval(renew);
      document.removeEventListener("visibilitychange", onVisibility);
      release();
    };
  }, [full, sessionId]);

  const send = (data: string) => {
    setError(null);
    void writeManagedTerminal(sessionId, data).catch(() => setError(t.chat.remoteKeyFailed));
  };

  // 发图片和文件：先传到电脑上存好，发送时把路径和一句「请读取这些文件」一起写进终端（与对话页同一套
  // 写法）。手机上没法往终端里粘贴图片（用户反馈）。
  const addFiles = async (files: File[]) => {
    if (!files.length) return;
    setUploading((count) => count + 1);
    setError(null);
    const results = await Promise.allSettled(files.slice(0, 12).map(async (picked) => {
      const file = await prepareUploadQueued(picked);
      const path = await savePastedAttachment(file.name || "pasted.png", base64OfBuffer(await file.arrayBuffer()));
      return attachmentOf(path);
    }));
    setUploading((count) => count - 1);
    const fresh = results.flatMap((entry) => (entry.status === "fulfilled" ? [entry.value] : []));
    const failed = results.find((entry): entry is PromiseRejectedResult => entry.status === "rejected");
    if (failed) setError(failed.reason instanceof UploadPrepareError ? t.chat.photoHeicUnsupported : formatBackendError(failed.reason, t.locale));
    setAttachments((current) => [...current, ...fresh].slice(0, 12));
  };

  const submit = () => {
    if (uploading > 0 || (!text && !attachments.length)) return;
    const body = promptWithAttachments(text, attachments, t.chat.attachmentInstruction);
    // 多行（带附件说明）包成粘贴写进去，换行才不会被当成回车提前发出。文字与回车分两次写、中间隔一拍
    // （同 ChatWindow 的 SUBMIT_GAP_MS）：同一块里的回车会被 TUI 当成粘贴内容的一部分，只换行不提交。
    send(body.includes("\n") ? `\x1b[200~${body}\x1b[201~` : body);
    window.setTimeout(() => send("\r"), 250);
    setText("");
    setAttachments([]);
  };

  // 只留有字的行，并去掉首尾空行：终端满屏多是空白，手机上要省竖向空间。整页按终端宽度排好了，不再折行。
  const visible = (lines ?? []).map((line) => line.replace(/\s+$/, ""));
  while (visible.length && !visible[0]) visible.shift();
  while (!full && visible.length && !visible[visible.length - 1]) visible.pop();
  const screenText = visible.join("\n");
  // 整页画面贴底：CLI 的输入框和最新输出在最下面，手机上先看到的应该是它们。
  useEffect(() => {
    const el = screenRef.current;
    if (full && el) el.scrollTop = el.scrollHeight;
  }, [full, screenText]);

  return (
    <div className={"chat-remote-keys" + (full ? " is-full" : "")}>
      {full ? (
        <div ref={screenRef as React.RefObject<HTMLDivElement>} className={"chat-remote-screen" + (painting ? " is-xterm" : "")}
          aria-label={t.chat.remoteScreenLabel}>
          <div ref={xtermHostRef} className={"chat-remote-xterm" + (painting ? "" : " is-idle")} />
          {!painting && (visible.length ? screenText : t.chat.remoteScreenEmpty)}
        </div>
      ) : (
        <pre ref={screenRef as React.RefObject<HTMLPreElement>} className="chat-remote-screen" aria-label={t.chat.remoteScreenLabel}>
          {visible.length ? screenText : t.chat.remoteScreenEmpty}
        </pre>
      )}
      {/* 整页时按键一行横向滑动，回车固定在最右：它最常用，不能被滑出屏幕。 */}
      <div className="chat-remote-keyrow">
        <div className="chat-remote-keyscroll">
          {KEYS.map((key) => (
            <button type="button" key={key.label} aria-label={key.aria} onClick={() => send(key.data)}>{key.label}</button>
          ))}
        </div>
        <button type="button" className="is-enter" onClick={() => send("\r")}>{t.chat.remoteKeyEnter}</button>
      </div>
      {attachments.length > 0 && (
        <div className="chat-remote-files" data-testid="remote-files">
          {attachments.map((file) => (
            <span key={file.path} className="chat-remote-file">
              <span className="chat-remote-file-name">{file.name}</span>
              <button type="button" aria-label={`${t.chat.removeAttachment} ${file.name}`}
                onClick={() => setAttachments((items) => items.filter((item) => item.path !== file.path))}>×</button>
            </span>
          ))}
        </div>
      )}
      <form
        className="chat-remote-type"
        onSubmit={(event) => { event.preventDefault(); submit(); }}
      >
        <button type="button" className="chat-remote-attach" aria-label={t.chat.remoteAttach} aria-busy={uploading > 0 || undefined}
          onClick={() => fileRef.current?.click()}>＋</button>
        <input ref={fileRef} type="file" multiple hidden data-testid="remote-file-input"
          onChange={(event) => { const files = Array.from(event.target.files ?? []); event.target.value = ""; void addFiles(files); }} />
        <input
          value={text}
          onChange={(event) => setText(event.target.value)}
          onPaste={(event) => {
            const files = Array.from(event.clipboardData?.files ?? []);
            if (!files.length) return;
            event.preventDefault();
            void addFiles(files);
          }}
          placeholder={t.chat.remoteTypePlaceholder}
          enterKeyHint="send"
          autoCapitalize="off"
          autoCorrect="off"
          spellCheck={false}
        />
        <button type="submit" disabled={!text && !attachments.length} {...busyProps(uploading > 0)}>{t.chat.remoteTypeSend}</button>
      </form>
      {error && <span className="chat-remote-keys-error" role="alert">{error}</span>}
    </div>
  );
}
