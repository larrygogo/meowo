import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { fitRemoteTerminal, managedTerminalPainted, managedTerminalScreen, managedTerminalSnapshot, savePastedAttachment, writeManagedTerminal } from "../../api";
import { useT } from "../../i18n";
import { busyProps } from "../../busyButton";
import { formatBackendError } from "../../i18n/errors";
import { type Attachment, attachmentOf, base64OfBuffer, loadStoredDrafts, promptWithAttachments, saveStoredDraft } from "./drafts";
import { prepareUploadQueued, UploadPrepareError } from "./prepareUpload";
import type { ITheme } from "@xterm/xterm";
import { subscribeTerminalTheme, terminalContrastRatio, terminalTheme } from "../terminalTheme";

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
/** 手指滚动或按键送给 CLI 之后，画面要靠下一拍轮询才换。900ms 一拍时全屏 TUI 里拖动看着一顿一顿的
 * （2026-12-04 用户：终端滚动起来非常卡顿）。写入后改成 120ms 一拍，停手 1.2 秒后回到常速。 */
const SCREEN_FAST_POLL_MS = 120;
const SCREEN_FAST_WINDOW_MS = 1200;
/** 整页画面续占终端尺寸的间隔，要比后端的占用时长（15 秒）短得多。 */
const FIT_RENEW_MS = 5000;
/** 终端最少排多少列：再窄 CLI 自己的界面就挤坏了，宁可横向滚动。 */
const MIN_COLS = 40;
/** 终端最少排多少行。键盘弹起后可视区只剩三百来像素，行数下限定高了，画面框装不下会把整页顶出屏幕
 *  （2026-12-04 用户真机截图：输入框一出来页面被挤压）。 */
const MIN_ROWS = 4;
/** 手机 xterm 的回看行数。 */
const SCROLLBACK_LINES = 2000;

function decodeBase64(data: string): Uint8Array {
  const binary = atob(data);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i);
  return bytes;
}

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
  return { cols: Math.max(MIN_COLS, Math.floor(width / charW)), rows: Math.max(MIN_ROWS, Math.floor(height / lineH)) };
}

/** 只读画面用到的那点 xterm 能力。 */
type XtermLike = {
  cols: number; rows: number; resize(cols: number, rows: number): void; write(data: string | Uint8Array): void; dispose(): void;
  reset(): void; scrollLines(amount: number): void;
  options?: { theme?: ITheme; minimumContrastRatio?: number };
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
      // 回看区：手机上往上翻看 CLI 之前的输出。
      scrollback: SCROLLBACK_LINES,
      fontSize,
      fontFamily: style.fontFamily,
      theme: terminalTheme(),
      minimumContrastRatio: terminalContrastRatio(),
      allowProposedApi: false,
    });
    term.open(host);
    return term as unknown as XtermLike;
  } catch {
    return null;
  }
}

/// 滚动往哪送：全屏 TUI（Claude Code 的全屏界面、vim、less）跑在备用屏上，备用屏没有回看区，
/// 翻的是 TUI 自己的内容。做法取自 Orca 手机端（mouse-input-encoding.ts，MIT）：TUI 开了鼠标上报就发
/// 滚轮事件给它；在备用屏但没开鼠标上报就发上下方向键；只有普通屏才翻 xterm 自己的回看区。
/// `modes` 是后端跟踪到的、此刻开着的私有模式（快照的 modes：1049 备用屏、1000-1003 鼠标上报、1006 SGR 编码）。
/// `lines` 为负 = 往上翻（看更早的内容）。
export function scrollInput(modes: readonly number[], lines: number, cols: number, rows: number): string | null {
  const count = Math.min(Math.abs(lines), 10);
  if (!count) return "";
  const mouse = modes.some((mode) => mode === 1000 || mode === 1002 || mode === 1003);
  if (mouse) {
    const code = lines < 0 ? 64 : 65;
    const col = Math.max(1, Math.ceil(cols / 2));
    const row = Math.max(1, Math.ceil(rows / 2));
    const one = modes.includes(1006)
      ? `\x1b[<${code};${col};${row}M`
      : `\x1b[M${String.fromCharCode(32 + code, 32 + Math.min(col, 223), 32 + Math.min(row, 223))}`;
    return one.repeat(count);
  }
  if (modes.some((mode) => mode === 1049 || mode === 47 || mode === 1047)) return (lines < 0 ? "\x1b[A" : "\x1b[B").repeat(count);
  return null;
}

/// 手指上下拖动翻页。xterm 6 的滚动区是自绘的，iOS 上拖不动（2026-12-04 用户：终端在手机上无法滚动），
/// 按拖动距离折算成行数交给 `onLines`；松手后带一点惯性，手感接近原生滚动。用捕获阶段监听，
/// 不让 xterm 自己的触摸处理先吞掉。
function attachTouchScroll(host: HTMLElement, onLines: (lines: number) => void, lineHeight: () => number): () => void {
  let lastY = 0;
  let lastT = 0;
  let carry = 0;
  let velocity = 0;
  let frame = 0;
  const scrollBy = (px: number) => {
    carry += px;
    const lines = Math.trunc(carry / lineHeight());
    if (lines) {
      onLines(lines);
      carry -= lines * lineHeight();
    }
  };
  const onStart = (event: TouchEvent) => {
    cancelAnimationFrame(frame);
    lastY = event.touches[0]?.clientY ?? 0;
    lastT = event.timeStamp;
    carry = 0;
    velocity = 0;
  };
  const onMove = (event: TouchEvent) => {
    const y = event.touches[0]?.clientY ?? lastY;
    const dy = lastY - y;
    const dt = Math.max(1, event.timeStamp - lastT);
    velocity = dy / dt;
    lastY = y;
    lastT = event.timeStamp;
    scrollBy(dy);
    // 拖的是终端回看区，不让整页跟着回弹。
    if (event.cancelable) event.preventDefault();
  };
  const onEnd = () => {
    let v = velocity * 16;
    const glide = () => {
      if (Math.abs(v) < 0.5) return;
      scrollBy(v);
      v *= 0.92;
      frame = requestAnimationFrame(glide);
    };
    glide();
  };
  host.addEventListener("touchstart", onStart, { passive: true, capture: true });
  host.addEventListener("touchmove", onMove, { passive: false, capture: true });
  host.addEventListener("touchend", onEnd, { passive: true, capture: true });
  return () => {
    cancelAnimationFrame(frame);
    host.removeEventListener("touchstart", onStart, { capture: true });
    host.removeEventListener("touchmove", onMove, { capture: true });
    host.removeEventListener("touchend", onEnd, { capture: true });
  };
}

/** `full`：CLI 会话的整页画面（RemoteCliView），画面占满剩余高度、新内容出来时贴底。默认是卡片里的兜底小窗。 */
export function RemoteTerminalKeys({ sessionId, full = false }: { sessionId: number; full?: boolean }) {
  const t = useT();
  const [lines, setLines] = useState<string[] | null>(null);
  // 整页的草稿按会话存（与对话页共用同一份）：切到别的会话再回来，没发的字和附件还在，
  // 也不会带到别的会话里（2026-12-04 用户：每个会话的终端还是对话页面状态单独保存）。
  const [stored] = useState(() => (full ? loadStoredDrafts().get(sessionId) : undefined));
  const [text, setText] = useState(stored?.prompt ?? "");
  const [attachments, setAttachments] = useState<Attachment[]>(stored?.attachments ?? []);
  useEffect(() => {
    if (full) saveStoredDraft(sessionId, text, attachments);
  }, [full, sessionId, text, attachments]);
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
  /** 画面轮询的「刚写过、加快取一阵」开关，按键发送也要用。 */
  const kickRef = useRef<(() => void) | null>(null);

  useEffect(() => {
    let cancelled = false;
    let timer = 0;
    let term: XtermLike | null = null;
    let stopTouch: (() => void) | null = null;
    const stopTheme = subscribeTerminalTheme(() => {
      if (!term?.options) return;
      term.options.theme = terminalTheme();
      term.options.minimumContrastRatio = terminalContrastRatio();
    });
    /** 后端跟踪到的、此刻开着的私有模式（备用屏、鼠标上报），决定手指滚动往哪送。 */
    let modes: number[] = [];
    // 发给 TUI 的滚动攒 50ms 一批：拖动和惯性每帧都会折出一两行，逐帧一条请求会把远程桥塞满（探针实测一次拖动 15 条）。
    let pendingLines = 0;
    let flushTimer = 0;
    const flushScroll = () => {
      flushTimer = 0;
      const lines = pendingLines;
      pendingLines = 0;
      if (!term || !lines) return;
      const input = scrollInput(modes, lines, term.cols, term.rows);
      if (input) void writeManagedTerminal(sessionId, input).then(() => kick(), () => {});
    };
    const onLines = (lines: number) => {
      if (!term) return;
      if (scrollInput(modes, lines, term.cols, term.rows) === null) {
        term.scrollLines(lines);
        return;
      }
      pendingLines += lines;
      if (!flushTimer) flushTimer = window.setTimeout(flushScroll, 50);
    };
    /** 已写进 xterm 的输出位置；null = 还没对齐，下一拍整屏重来。 */
    let end: number | null = null;
    // 整页用只读的 xterm 画，带颜色（2026-12-04 用户问「我们做的这个终端有颜色吗」），也能往上翻
    // （同日用户：终端在手机上无法滚动）。对齐一次：先把电脑上留着的输出（backlog）写进去当回看区，
    // 再写一屏带样式的整屏盖住可见区，记下这一屏画到的位置；之后每拍只取这之后的新输出写进去，
    // 滚出屏幕的行自然进 xterm 的回看区。终端尺寸变了、或者增量接不上（backlog 被挤掉一截），就重新对齐。
    // 卡片里的兜底小窗照旧只取文字，省流量。
    const align = async (): Promise<boolean> => {
      const host = xtermHostRef.current;
      if (!host) return false;
      const history = await managedTerminalSnapshot(sessionId);
      const frame = await managedTerminalPainted(sessionId);
      if (!frame || !frame.cols || !frame.rows || cancelled) return false;
      if (!term) {
        term = await createScreenTerminal(host);
        if (!term || cancelled) { term?.dispose(); term = null; return false; }
        cellRef.current = cellOf(term);
        refitRef.current?.();
        const created = term;
        stopTouch = attachTouchScroll(host, onLines, () => cellOf(created)?.height ?? 17);
      }
      term.reset();
      term.resize(frame.cols, frame.rows);
      modes = history.modes ?? [];
      // 回放基线同桌面终端（ManagedTerminal 的 replayBaseline）：backlog 只留最近 1 MiB，TUI 启动时只发一次的
      // 备用屏、鼠标上报开关可能早被挤掉，先按后端跟踪到的模式补上，再回放。
      term.write("\x1b[?25l" + modes.map((mode) => `\x1b[?${mode}h`).join(""));
      if (history.data && history.endOffset <= frame.end) term.write(decodeBase64(history.data));
      term.write(frame.data);
      end = frame.end;
      return true;
    };
    const paint = async (): Promise<boolean> => {
      if (!term || end === null) return align();
      const next = await managedTerminalSnapshot(sessionId, end);
      if (cancelled || !term) return false;
      if (!next.active || next.startOffset > end || next.endOffset < end
        || (next.cols && next.rows && (next.cols !== term.cols || next.rows !== term.rows))) {
        return align();
      }
      modes = next.modes ?? modes;
      if (next.endOffset > end && next.data) {
        term.write(decodeBase64(next.data));
        end = next.endOffset;
      }
      return true;
    };
    const readText = () => managedTerminalScreen(sessionId).then((screen) => {
      if (cancelled) return;
      setPainting(false);
      setLines(screen);
    });
    let inflight = false;
    let fastUntil = 0;
    const schedule = () => {
      window.clearTimeout(timer);
      timer = window.setTimeout(tick, Date.now() < fastUntil ? SCREEN_FAST_POLL_MS : SCREEN_POLL_MS);
    };
    /** 刚往终端写了东西：接下来一小段加快取画面；正在取的那一拍结束后自然按快节奏排下一拍。 */
    const kick = () => {
      if (cancelled) return;
      fastUntil = Date.now() + SCREEN_FAST_WINDOW_MS;
      if (!inflight) schedule();
    };
    kickRef.current = kick;
    const tick = () => {
      inflight = true;
      const work: Promise<void> = full
        ? paint().catch(() => false).then((painted) => {
          if (!painted) return readText();
          if (!cancelled) setPainting(true);
        })
        : readText();
      void work
        .catch(() => {})
        .finally(() => { inflight = false; if (!cancelled) schedule(); });
    };
    tick();
    return () => { cancelled = true; kickRef.current = null; window.clearTimeout(timer); window.clearTimeout(flushTimer); stopTheme(); stopTouch?.(); term?.dispose(); cellRef.current = null; };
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
    void writeManagedTerminal(sessionId, data).then(() => kickRef.current?.(), () => setError(t.chat.remoteKeyFailed));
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
    setError(null);
    void writeManagedTerminal(sessionId, body.includes("\n") ? `\x1b[200~${body}\x1b[201~` : body)
      .then(() => window.setTimeout(() => send("\r"), 250), () => setError(t.chat.remoteKeyFailed));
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
