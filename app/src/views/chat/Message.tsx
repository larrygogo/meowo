import { memo, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useFlash } from "../../hooks/useFlash";
import { collectGallery, galleryAttrs, Lightbox, type GalleryItem } from "./Lightbox";
import { safeFileSrc } from "../../assetSrc";
import { useT } from "../../i18n";
import { deliveryStatusLabel } from "../../i18n/statusVocab";
import { attachmentInstructionEn, attachmentInstructionZh } from "../../i18n/attachmentInstruction";
import { allowImagePreview, revealTerminalPath, type ChatItem } from "../../api";
import { fileKindIcon } from "./FileCard";
import type { CompactionDetail } from "../../generated/contracts/CompactionDetail";
import { ChatMarkdown, PlainMarkdown } from "../ChatMarkdown";
import { ErrorBoundary } from "../../ErrorBoundary";
import { parseUserText, type CrossMessage } from "./localCommand";
import { parseNoticeKind, parseRequestKind, parseRetryKind } from "../../chat/journal";
import { RequestRecordRow } from "../chatsession/RequestRecord";
import { copyPlainText } from "./clipboard";
import { fmtSpan, stripAnsi } from "./shared";
import { ChatActionsContext } from "./chatActions";
import { REJECTED_LABEL } from "./rejectedRecovery";
import { EchoActionsContext, EchoPhaseContext, outgoingIdOf, type EchoActions } from "./outgoingPrompts";
import { useRememberedDetails, useRememberedOpen } from "./foldMemory";
import { FILE_TOKEN_REFRESHED_EVENT, IMAGE_LOAD_FAILED_EVENT, remoteUi } from "../../remoteMode";
import { openSettingsAt } from "../../settingsNav";
import { Icon } from "../../icons/Icon";
import { icCopy, icImage, icLightbulb, icSwap, icUndo } from "../../icons/glyphs.chat";
import { icAlert, icCheck, icTerminal } from "../../icons/glyphs";
import { busyProps } from "../../busyButton";
import { ReplyOutline, useOutline } from "./ReplyOutline";
import { NewRowsMark } from "./newRows";
import { findQuoteSource, revealQuoteSource, splitUserQuotes } from "./QuoteSelection";

export function MessageCopyButton({ text, className = "chat-message-copy" }: { text: string; className?: string }) {
  const t = useT();
  const { shown: copied, flash: flashCopied, fx: copiedFx } = useFlash();
  const copy = () => {
    void copyPlainText(text).then((ok) => { if (ok) flashCopied(); });
  };
  const label = copied ? t.chat.messageCopied : t.chat.copyMessage;
  return (
    <button type="button" className={className + " fb-press" + copiedFx} aria-label={label} data-tip={label} onClick={copy}>
      {copied ? (
        <Icon glyph={icCheck} size={14} />
      ) : (
        <Icon glyph={icCopy} size={14} />
      )}
    </button>
  );
}

// Claude Code 把粘贴/引用的图片在 transcript 里记成一行「[Image: source: <本地路径>]」。
// 原样渲染就是在气泡里摊一整行 C:\Users\... 路径——对话里最脏的元素。渲染成缩略图
// （asset 协议已启用，scope 限定在各账号的 image-cache 与 meowo-paste 图片目录，见
// tauri.conf.json）；scope 外/文件已删时 onError 回退成文件名徽章。
// 路径**任何形式都不上屏**——包括 title：hover 提示与读屏都会念出它，而本地路径常含
// 用户名等身份信息。要看是哪张图，缩略图本身与文件名就够了。
const IMAGE_REF = /\[Image(?: #\d+)?: source: ([^\]]+?)\]/g;

// kimi 文本回退时不吃指令里的路径行,附件行「- <图片绝对路径>」原文落进 transcript
// (claude 会转成上面的 [Image: source: …] 引用行)。有指令头时把这类行也抽成 chip。
// 只认 Windows 绝对路径(盘符 + 反斜杠,与实测形态一致);路径可含空格,故不按空白切、
// 整行捕获到扩展名收尾。扩展名口径与 ChatWindow 的 IMAGE_EXTENSIONS 保持一致。
const IMAGE_PATH_LINE = /^- ([A-Za-z]:\\.+\.(?:png|jpe?g|gif|webp|bmp|svg))\s*$/i;

/** 附件指令头（composer 注入给 CLI 的那句，见 i18n 的 attachmentInstruction）。
 *  图片已渲染成缩略图时，这句对人是纯噪音——按下方规则剥掉。直接从两份字典共用的那一处真源
 *  派生（attachmentInstruction("") 去掉附件列表后 trim），不手抄原句：文案改动自动跟上，
 *  历史消息无论当时用哪种语言写下都认（评审：手抄字面量会在改文案时静默失效）。
 *  不引整份 zh/en 字典：那样会把按需加载的另一种语言又静态拖回来（i18n/index.tsx）。 */
/** 本地绝对路径（Windows 盘符或 Unix 根），整行就是一个路径。用户附件的两种写法都用它认：
 *  指令头下的「- 路径」行，以及对话会话发送时接在正文后面的裸路径行（useChatSend：正文 + 每行一个路径）。
 *  Unix 路径至少两段（排除「/compact」这类斜杠命令）。 */
const ABS_PATH = /^(?:[A-Za-z]:[\\/].*[^\s\\/]|\/[^\s/][^/]*\/.*[^\s/])$/;
const IMAGE_EXT = /\.(?:png|jpe?g|gif|webp|bmp|svg)$/i;

const ATTACHMENT_INSTRUCTION_HEADERS = new Set(
  [attachmentInstructionZh, attachmentInstructionEn].map((make) => make("").trim()),
);

/** 把用户文本拆成「正文（去掉图片引用行）+ 图片路径列表」。图片不混排在文字里：
 *  气泡是「说的话」，图片是附件，各归各的（正文里的 [Image #N] 指代照旧保留）。
 *  图片来源有两种形态：claude 式 [Image: source: …] 引用行，以及 kimi 文本回退时
 *  的「- <图片绝对路径>」附件行（仅在有附件指令头时抽取，见下方 IMAGE_PATH_LINE）。
 *  导出给 ChatWindow 的 ↑ 召回复用：召回只回填正文，口径必须与气泡渲染一致。 */
export function splitUserText(text: string): { body: string; images: { path: string; key: string }[]; files: { path: string; key: string }[] } {
  const matches = [...text.matchAll(IMAGE_REF)];
  const images = matches.map((match, index) => ({ path: match[1].trim(), key: `${match.index}:${index}` }));
  const files: { path: string; key: string }[] = [];
  // 无图片引用也不能早退：CLI 会把附件行「- <路径>」里的图片路径吃掉、转成独立
  // image 块，文本只剩指令头 + 光杆「-」——这形状同样要剥（实拍回归）。
  // 逐行抽引用，只删「原行确实含图片引用、抽走后只剩空白或空弹头」的行——
  // 曾按全文过滤 trim()==="-" 的行，把用户自己写的独立「-」行也误删了（评审确认）。
  const kept: string[] = [];
  for (const line of text.split("\n")) {
    const stripped = line.replace(IMAGE_REF, "");
    const leftover = stripped.trim();
    if (stripped !== line && (leftover === "" || leftover === "-")) continue;
    kept.push(stripped);
  }
  // 指令头连同其后紧跟的光杆「-」行（附件残行）一起处理：残行总是剥；仍有实质
  // 附件行（非图片路径「- xxx」）时保留头，否则头也剥。用户自己写的孤立「-」
  // 不紧跟在指令头后，不受影响。
  // 消息是否经附件机制发出(有指令头):独行光杆只在此前提下、且仅剥「文本最顶端那段
  // 机器前缀」——CC 把光杆「[Image #N]」挪到提交文本最前,始终排在用户正文之前。一旦
  // 遇到第一行真实内容就停止,用户正文里手打的孤立「[Image #N]」照旧保留(此前全消息
  // 范围剥,把用户写的指代也吃了——desktop 回归)。
  const hasInstructionHeader = kept.some((line) =>
    ATTACHMENT_INSTRUCTION_HEADERS.has(line.replace(/\[Image #\d+\]\s*/g, "").trim()),
  );
  // kimi 式「指令头 + 图片路径行」:文本回退时 kimi 不吃路径行,「- C:\…\image.png」
  // 原样落进文本。有指令头时把这些行抽成 chip 并剥掉——剥在判头保留之前,这样
  // 「头 + 纯图片路径行」会走「无实质附件行 → 头也剥」的既有分支;混排的非图片
  // 「- xxx」附件行留下,头按既有语义保留。无指令头时不动:用户手打的「- 路径」
  // 列表是正文内容。
  if (hasInstructionHeader) {
    const withoutImagePaths: string[] = [];
    for (let i = 0; i < kept.length; i++) {
      const match = IMAGE_PATH_LINE.exec(kept[i].trim());
      if (match) {
        images.push({ path: match[1], key: `path:${i}` });
        continue;
      }
      // 非图片的附件行同样抽成文件卡，不再把「- C:\…\a.pdf」原样摊在气泡里（2026-12-04 用户：
      // 「发送的图片，文件等在气泡里的展示都还需要再优化」）。抽走后头没有实质附件行，跟着剥掉。
      const line = kept[i].trim();
      if (line.startsWith("- ") && ABS_PATH.test(line.slice(2).trim())) {
        files.push({ path: line.slice(2).trim(), key: `file:${i}` });
        continue;
      }
      withoutImagePaths.push(kept[i]);
    }
    kept.length = 0;
    kept.push(...withoutImagePaths);
  } else {
    // 对话会话发附件是「正文 + 每行一个裸路径」（useChatSend），没有指令头：只认消息末尾连续的整行路径，
    // 正文中间提到的路径照旧是正文。
    let end = kept.length;
    while (end > 0 && kept[end - 1].trim() === "") end--;
    let start = end;
    while (start > 0 && ABS_PATH.test(kept[start - 1].trim())) start--;
    if (start < end) {
      for (let i = start; i < end; i++) {
        const path = kept[i].trim();
        (IMAGE_EXT.test(path) ? images : files).push({ path, key: `tail:${i}` });
      }
      kept.length = start;
    }
  }
  let inLeadingRefs = hasInstructionHeader;
  const body: string[] = [];
  for (let i = 0; i < kept.length; i++) {
    const line = kept[i];
    // CC 把粘贴图片的光杆指代「[Image #N]」挪到提交文本最前:可能与指令头粘成一行
    // (「[Image #1]请读取并结合…」),也可能独占一行——判头前先剥掉它,否则精确
    // 比对失配,整段样板漏进气泡(远程发图实拍)。带 source 的完整引用行已在上一轮抽走。
    const bareStripped = line.replace(/\[Image #\d+\]\s*/g, "");
    if (!ATTACHMENT_INSTRUCTION_HEADERS.has(bareStripped.trim())) {
      // 顶端机器前缀里的独行光杆指代(图片已由 image 块渲染),剥。
      if (inLeadingRefs && bareStripped.trim() === "" && line.trim() !== "") continue;
      // 第一行真实内容(空行不计):机器前缀结束,此后不再剥独行指代。
      if (line.trim() !== "") inLeadingRefs = false;
      body.push(line);
      continue;
    }
    let j = i + 1;
    while (j < kept.length && kept[j].trim() === "-") j++;
    // 头要保留(还有非图片附件行)时也用剥过指代的版本:图片已是缩略图,光杆指代无信息。
    if (kept[j]?.trim().startsWith("- ")) body.push(bareStripped);
    i = j - 1;
  }
  return { body: body.join("\n").trim(), images, files };
}

/** 跨会话消息块：另一个 Claude 会话经 SendMessage 发来的一条消息。
 *  它是真的对话内容（不是 <task-notification> 那种机器记录），所以正文直接可读；
 *  但复核回执这类消息动辄几十行，收起态限高 220px，超出才给「展开全部」。
 *  超没超按实测判（scrollHeight vs clientHeight），不按字数猜——同样行数的中英文、
 *  带不带长 URL，渲染出来的高度差很多。 */
function CrossMessageBlock({ message }: { message: CrossMessage }) {
  const t = useT();
  const [expanded, setExpanded] = useState(false);
  const bodyRef = useRef<HTMLDivElement>(null);
  const [overflowing, setOverflowing] = useState(false);
  useEffect(() => {
    const el = bodyRef.current;
    if (!el) return;
    // +4 容差：亚像素行高会让恰好齐平的块虚报溢出，白挂一个点了没变化的按钮。
    const measure = () => setOverflowing(el.scrollHeight > el.clientHeight + 4);
    measure();
    // 只在文本变化时量一次是不够的（复核指出）：窗口变窄会让原本齐平的消息超高、
    // 变宽则相反，不复测就出现「短消息挂着展开钮」或「该有钮的没有」。
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, [message.text]);
  return (
    <div className="chat-crossmsg">
      <div className="chat-crossmsg-head">
        <span className="chat-crossmsg-icon" aria-hidden="true">
          <Icon glyph={icSwap} size={12} />
        </span>
        <span className="chat-crossmsg-from">{message.fromName || (message.agent ? t.chat.agentMessageFrom : t.chat.crossMessageUnknown)}</span>
        {/* 权限模式只在**非默认**时显示：default 是常态，写出来只是噪声。 */}
        {message.mode && message.mode !== "default" && (
          <span className="chat-crossmsg-mode">{message.mode}</span>
        )}
        <span className="chat-crossmsg-label">{message.agent ? t.chat.agentMessage : t.chat.crossMessage}</span>
      </div>
      <div ref={bodyRef} className={"chat-crossmsg-body" + (expanded ? " is-expanded" : overflowing ? " is-clipped" : "")}>
        <div className="chat-text">{message.text}</div>
      </div>
      {/* 收起态只在真的超高时给按钮；展开后保留「收起」，长消息才收得回去。 */}
      {(overflowing || expanded) && (
        <button type="button" className="chat-crossmsg-more" onClick={() => setExpanded((v) => !v)}>
          {expanded ? t.chat.approvalCollapse : t.chat.approvalExpand}
        </button>
      )}
    </div>
  );
}

/** 图片缩略图 + 点开灯箱。导出给 composer 的附件条复用：粘贴的图片与 transcript
 *  里的图片走同一套预览（按路径走 convertFileSrc，asset 读不到时回退文件名 chip）。 */
export function ImageRef({ path }: { path: string }) {
  const [failed, setFailed] = useState(false);
  const [expanded, setExpanded] = useState<{ items: GalleryItem[]; index: number } | null>(null);
  // 第一次加载失败多半是 asset 白名单没放行这个目录（拖进来、文件对话框选的图）：请宿主只放行这一个
  // 文件，带着新参数重试一次（失败的那次结果浏览器可能缓存着）。放行不了或重试还失败才退回文件名。
  // first：原地址；allowing：已失败、等宿主放行（地址不变，不会再触发 onError）；retry：放行后换地址重试。
  const [stage, setStage] = useState<"first" | "allowing" | "retry">("first");
  const name = path.split(/[\\/]/).pop() || path;
  // 远程端失败时可能只是 /file 凭据过期（桌面重启换代），挂着等 transport 重领后重试。
  // 桌面端没人派发该事件，失败即终态，行为不变。
  useEffect(() => {
    if (!failed) return;
    const retry = () => setFailed(false);
    window.addEventListener(FILE_TOKEN_REFRESHED_EVENT, retry);
    return () => window.removeEventListener(FILE_TOKEN_REFRESHED_EVENT, retry);
  }, [failed]);
  // 网络共享路径不进 asset 协议、也不请宿主放行（见 assetSrc.ts），直接按读不到显示。
  const base = safeFileSrc(path);
  if (failed || base === null) {
    return (
      <span className="chat-image-chip" data-tip={name}>
        <Icon glyph={icImage} size={12} />
        <span>{name}</span>
      </span>
    );
  }
  const src = stage === "retry" ? `${base}${base.includes("?") ? "&" : "?"}preview=1` : base;
  return (
    <>
      <button type="button" className="chat-image-thumb-btn" data-tip={name} {...galleryAttrs({ src, name, path })}
        onClick={(event) => setExpanded(collectGallery(event.currentTarget, { src, name, path }))}>
        <img className="chat-image-thumb" src={src} alt={name} loading="lazy" referrerPolicy="no-referrer" onError={() => {
          if (stage === "first" && !remoteUi()) {
            setStage("allowing");
            const giveUp = () => { setFailed(true); window.dispatchEvent(new CustomEvent(IMAGE_LOAD_FAILED_EVENT)); };
            void allowImagePreview(path).then((allowed) => { if (allowed) setStage("retry"); else giveUp(); }).catch(giveUp);
            return;
          }
          if (stage === "allowing") return;
          setFailed(true);
          window.dispatchEvent(new CustomEvent(IMAGE_LOAD_FAILED_EVENT));
        }} />
      </button>
      {/* 灯箱走 portal（在 Lightbox 内）：消息块开着 content-visibility（paint 包含），
          fixed 覆盖层留在消息里会被裁剪在消息框内。 */}
      {expanded && <Lightbox items={expanded.items} index={expanded.index} onClose={() => setExpanded(null)} />}
    </>
  );
}

function ImageRow({ images }: { images: { path: string; key: string }[] }) {
  return (
    <div className="chat-image-row">
      {images.map((image) => <ImageRef path={image.path} key={image.key} />)}
    </div>
  );
}

/** 该条用户消息是否**只有**图片（无正文）。是则返回图片路径，供 Transcript 把连续的
 *  纯图片消息合并成一行——Claude Code 把一次多图粘贴记成连续多条独立消息，逐条渲染
 *  就是竖着摞一列，而用户视角那是「一次发的几张图」。 */
export function imageOnlyPaths(text: string): string[] | null {
  const { body, images, files } = splitUserText(text);
  // 带文件卡的不算纯图片：合并块只画图，文件会丢。
  return !body && images.length > 0 && files.length === 0 ? images.map((image) => image.path) : null;
}

/** 连续纯图片消息合并后的展示块（Transcript 专用）。 */
export function UserImageGroup({ paths, anchorId }: { paths: string[]; anchorId?: string }) {
  return (
    <>
    {anchorId && <NewRowsMark id={anchorId} />}
    <article className="chat-message is-user has-images" data-msg-id={anchorId}>
      <UserBubbleText id={anchorId ?? paths.join("|")} body="" images={paths.map((path, index) => ({ path, key: `${index}:${path}` }))} />
    </article>
    </>
  );
}

/** 思考过程块：恒为收起的一行灰字，点开看全文。2026-10 用户对照 Kimi 客户端实拍
 *  嫌对话区拥挤，定为「思考过程收成一行」——此前短思考摊开、长思考露 6 行预览，
 *  每轮都多出一段灰字。开合只随用户点击变（按会话记住），流式更新不会把它弹开。 */
export function ReasoningBlock({ id, text, timestamp, nextStamp = null, live = false }: { id: string; text: string; timestamp: string | null; nextStamp?: string | null; live?: boolean }) {
  const t = useT();
  // live 由时间线给：逐块流进来的思考排在最后、且会话在跑，才是「此刻正在想」。
  // 此前这里按条目类型判，而归并层把增量全转成了定稿类型，「思考中」从未出现过（走查 A3）。
  const reasoningDetails = useRememberedDetails(`reasoning:${id}`);
  const startedAt = Date.parse(timestamp ?? "");
  const [elapsed, setElapsed] = useState(() => (live && Number.isFinite(startedAt) ? Date.now() - startedAt : null));

  useEffect(() => {
    if (!live || !Number.isFinite(startedAt)) return;
    setElapsed(Date.now() - startedAt);
    const timer = setInterval(() => setElapsed(Date.now() - startedAt), 1000);
    return () => clearInterval(timer);
  }, [live, startedAt]);

  // 跑完的：用下一条非 meta 条目的时间戳收尾（思考自己没有结束时间）。
  // 还在跑的：每秒 tick，转定稿后数字停在最后一次 tick 上不再动。
  let span: string | null = null;
  if (elapsed !== null && elapsed >= 1000) {
    span = fmtSpan(elapsed);
  } else if (!live) {
    const endedAt = Date.parse(nextStamp ?? "");
    if (Number.isFinite(startedAt) && Number.isFinite(endedAt) && endedAt - startedAt >= 1000) {
      span = fmtSpan(endedAt - startedAt);
    }
  }

  // 展开的正文限高 320px、框内滚动（styles.css）：还在想的时候框里跟着最新一行走，不然新写的字都落在框外，
  // 要自己去框里往下滚。人在框里往上翻过就不再拽（同对话区的吸底规则），翻回框底接着跟。
  const bodyRef = useRef<HTMLDivElement>(null);
  const followBodyRef = useRef(true);
  const open = !!reasoningDetails.open;
  useLayoutEffect(() => {
    const el = bodyRef.current;
    if (!live || !open || !el || !followBodyRef.current) return;
    el.scrollTop = el.scrollHeight;
  }, [text, live, open]);
  const onBodyScroll = () => {
    const el = bodyRef.current;
    if (el) followBodyRef.current = el.scrollHeight - el.scrollTop - el.clientHeight <= 8;
  };

  return (
    <details className="chat-reasoning" data-enter-id={id} {...reasoningDetails}>
      <summary>
        <span className="chat-reasoning-icon" aria-hidden="true">
          <Icon glyph={icLightbulb} size={16} />
        </span>
        {live ? t.chat.reasoningLive : t.chat.reasoning}
        {span && <span className="chat-reasoning-time">{span}</span>}
        <span className="chat-tool-chevron">›</span>
      </summary>
      <div className="chat-md" ref={bodyRef} onScroll={onBodyScroll}><ChatMarkdown text={text} /></div>
    </details>
  );
}

/// memo：流式期间 items 引用每轮都变（Transcript 整棵重建），但未变化的条目经
/// reducer 的写时复制保持同一引用——memo 让重渲染只落在真正变化的那条上，
/// parseUserText / split 这类逐条解析不再全量重跑。
/// 回合出错卡。最新的那张带「继续」：失败只给一个最短的恢复动作（对照 Kimi 的
/// turnFailed 卡）——发一句「继续」让 Agent 接着做；旧的出错卡后面已有新内容，不出按钮。
///
/// 下一步（对照 Kimi 错误文案的「原因 + 下一步」）：登录失效时光点「继续」只会再错一次，
/// 要先说清该去登录；连不上 API 时提示查网络和代理。判据是后端写的中文标签（各 agent
/// 插件共用，见 claude classify_error / codex / opencode），其余标签照旧只给「继续」。
const LOGIN_ERROR_LABELS = new Set(["需要重新登录", "认证失败"]);
const NETWORK_ERROR_LABELS = new Set(["无法连接 API"]);
/// 接口拒收上下文本身（Kimi 不可重试的 400/413，见 kimi telemetry::failure）：重发同一段上下文
/// 多半再错（读了动图的会话连错 5 次），推荐撤回到出错那一轮之前（原话放回输入框，见
/// rejectedRecovery），撤不回时新开会话。「继续」仍保留：图片 blob 丢失的会话连错 6 次后，
/// 同一段上下文又重试成功了，两种 400 的字段一模一样，分不出哪种是死路。
const REJECTED_ERROR_LABELS = new Set([REJECTED_LABEL]);

export function TurnErrorCard({ id, label, text, latest }: { id: string; label: string; text: string; latest: boolean }) {
  const t = useT();
  const actions = useContext(ChatActionsContext);
  const [busy, setBusy] = useState(false);
  const login = LOGIN_ERROR_LABELS.has(label);
  const rejected = REJECTED_ERROR_LABELS.has(label);
  const hint = login ? t.chat.turnErrorLoginHint
    : rejected ? (actions?.undoRejected ? t.chat.turnErrorRejectedUndoHint : t.chat.turnErrorRejectedHint)
    : NETWORK_ERROR_LABELS.has(label) ? t.chat.turnErrorNetworkHint
    : null;
  return (
    <article className="chat-message is-turn-error" role="alert" data-enter-id={id}>
      <div className="chat-turn-error-label">
        <Icon glyph={icAlert} size={14} />
        {/* 标签是后端写的中文 sentinel，英文界面要经 errorLabels 翻译（看板卡片同一张表）。 */}
        {t.errorLabels[label] ?? label}
      </div>
      <div className="chat-text">{text}</div>
      {latest && hint && <div className="chat-turn-error-hint">{hint}</div>}
      {latest && actions && (
        <div className="chat-turn-error-actions">
          {/* 登录入口在设置的「账号」页。open_settings 是宿主命令，手机上点了没反应，不给。 */}
          {login && !remoteUi() && (
            <button type="button" className="chat-turn-error-continue" onClick={() => openSettingsAt("accounts")}>
              {t.chat.turnErrorLoginGo}
            </button>
          )}
          {rejected && actions.undoRejected && (
            <button type="button" className="chat-turn-error-continue" onClick={actions.undoRejected}>
              {t.chat.turnErrorUndo}
            </button>
          )}
          {rejected && actions.newSession && (
            <button type="button" className="chat-turn-error-continue" onClick={actions.newSession}>
              {t.chat.turnErrorNewSession}
            </button>
          )}
          <button
            type="button"
            className="chat-turn-error-continue"
            {...busyProps(busy, () => {
              setBusy(true);
              void actions.sendText(t.chat.turnErrorContinueText).finally(() => setBusy(false));
            })}
          >
            {t.chat.turnErrorContinue}
          </button>
        </div>
      )}
    </article>
  );
}

/// 用户消息页脚的「撤回」（对照 Kimi 的 undoTooltip「撤回消息」）：对话窗声明这条此刻可撤
///（当前段、非插话、会话空闲、CLI 支持）才出现，其余时候整颗不渲染，不留灰按钮。
function UndoButton({ id, text }: { id: string; text: string }) {
  const t = useT();
  const actions = useContext(ChatActionsContext);
  if (!actions?.undoFrom || !actions.undoableIds?.has(id)) return null;
  const undo = actions.undoFrom;
  return (
    <button type="button" className="chat-turn-copy" aria-label={t.chat.undoTip} data-tip={t.chat.undoTip} onClick={() => undo(id, text)}>
      <Icon glyph={icUndo} size={14} />
    </button>
  );
}

/// 用户气泡正文：超过 10 行收起并渐隐，底部给「展开全部」（对照 Kimi 的 u-text-wrap.is-clamped）。
/// 贴进来的一大段日志、报错原样摊开能占好几屏，回答被挤到看不见的地方；用户自己写的
/// 话通常一眼就认得，看开头足够。超没超按实测高度判（同 CrossMessageBlock），展开态按会话记住。
/// 用户附件里的一个文件：类型图标 + 文件名 + 大写扩展名（做法取自 Orca 的 NativeChatFileCard，MIT）。
/// 不显示大小：历史消息里只有路径，逐个去读文件大小不值得。点了在文件夹中定位；手机端宿主不放行
/// 任意路径定位，只展示。路径不上屏（同 ImageRef：常含用户名）。
function UserFileCard({ path }: { path: string }) {
  const t = useT();
  const name = path.split(/[\\/]/).pop() || path;
  const ext = /\.([a-z0-9]+)$/i.exec(name)?.[1]?.toUpperCase() ?? t.chat.attachmentFile;
  const body = (
    <>
      <span className="chat-user-file-icon" aria-hidden="true"><Icon glyph={fileKindIcon(name)} size={16} /></span>
      <span className="chat-user-file-text">
        <span className="chat-user-file-name">{name}</span>
        <span className="chat-user-file-meta">{ext}</span>
      </span>
    </>
  );
  if (remoteUi()) return <div className="chat-user-file">{body}</div>;
  return (
    <button type="button" className="chat-user-file" data-tip={t.chat.fileReveal} aria-label={`${name}，${t.chat.fileReveal}`}
      onClick={() => void revealTerminalPath("", path).catch(() => {})}>
      {body}
    </button>
  );
}

/// 用户气泡：附图在上、正文居中、文件卡在下，都在同一个气泡里（2026-12-04 用户要求优化附件展示，
/// 三版样稿对照后定：图片、文件和这句话是一条消息，拆到气泡外会读成几条）。图片是 80px 方块，
/// 点开看大图；做法取自 Orca 的 NativeChatUserMessageRow / NativeChatImageAttachments（MIT）。
function UserBubbleText({ id, body, images = [], files = [] }: {
  id: string;
  body: string;
  images?: { path: string; key: string }[];
  files?: { path: string; key: string }[];
}) {
  const t = useT();
  const [expanded, setExpanded] = useRememberedOpen(`user:${id}`, false);
  const textRef = useRef<HTMLDivElement>(null);
  const [overflowing, setOverflowing] = useState(false);
  useEffect(() => {
    const el = textRef.current;
    if (!el) return;
    // +4 容差：亚像素行高会让恰好 10 行的消息虚报溢出。
    const measure = () => setOverflowing(el.scrollHeight > el.clientHeight + 4);
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, [body]);
  const clamped = !expanded;
  // 选中回复「引用」进来的段落（QuoteSelection）发出后是 `> ` 开头的原文。照微信的引用回复：
  // 气泡里只放自己写的话，引的原文挪到气泡下方的灰色小框，点一下跳回原文。复制、撤回仍用原文。
  const { own, quotes } = useMemo(() => {
    const parts = splitUserQuotes(body);
    if (!parts.some((part) => part.quote)) return { own: body, quotes: [] as string[] };
    return {
      own: parts.filter((part) => !part.quote).map((part) => part.text).join("\n\n"),
      quotes: parts.filter((part) => part.quote).map((part) => part.text),
    };
  }, [body]);
  const hasBubble = Boolean(own) || images.length > 0 || files.length > 0;
  return (
    <>
    {hasBubble && <div className={"chat-user-text" + (clamped && overflowing ? " is-clamped" : "")}>
      {/* 气泡（底色、内边距）在外层，限高与渐隐落在正文层：深色主题气泡色是半透明 rgba，
          「渐变到气泡色」的遮罩盖不住字（UI 调研 chat #13 实拍无渐隐），只能对文字层 mask。
          正文层保留 .chat-text：正文排版规则与按 .chat-text 找正文的地方都不用改。 */}
      <div className={"chat-user-bubble" + (images.length || files.length ? " has-attachments" : "")}>
        {images.length > 0 && (
          <div className="chat-user-images">{images.map((image) => <ImageRef path={image.path} key={image.key} />)}</div>
        )}
        {own && <div ref={textRef} className={"chat-text chat-user-clip" + (clamped ? " is-clampable" : "")}>{own}</div>}
        {files.length > 0 && (
          <div className="chat-user-files">{files.map((file) => <UserFileCard path={file.path} key={file.key} />)}</div>
        )}
      </div>
      {(overflowing || expanded) && (
        <button type="button" className="chat-user-toggle" aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>
          {expanded ? t.chat.approvalCollapse : t.chat.approvalExpand}
        </button>
      )}
    </div>}
    {quotes.length > 0 && <div className="chat-user-quotes">{quotes.map((quote, index) => <UserQuoteRef text={quote} key={index} />)}</div>}
    </>
  );
}

/// 气泡下方的引用小框（微信引用回复的样子）：最多两行，点一下把原文滚到眼前并高亮那一段；
/// 原文已经不在页面上（被清屏、太早没加载）时，点了就地展开全文，不让点击落空。
function UserQuoteRef({ text }: { text: string }) {
  const t = useT();
  const [open, setOpen] = useState(false);
  return (
    <button
      type="button"
      className={"chat-user-quote" + (open ? " is-open" : "")}
      data-tip={open ? undefined : t.chat.quoteJumpTip}
      aria-expanded={open}
      onClick={(event) => {
        const range = findQuoteSource(event.currentTarget, text);
        if (range) revealQuoteSource(range);
        else setOpen(!open);
      }}
    >
      <span className="chat-user-quote-text">{text}</span>
    </button>
  );
}

/// 压缩分隔条（对照 Kimi 的「已自动压缩上下文（tokens）· 查看摘要」）：压缩后用户最想知道
/// 它还记得什么，摘要就是答案。摘要默认收起、限高滚动（动辄上万字），开合按会话记住。
/// provider 没给细节时退回一句「上下文已压缩」。
export function CompactDivider({ id, compaction, summary }: { id: string; compaction?: CompactionDetail | null; summary: string | null }) {
  const t = useT();
  const [open, setOpen] = useRememberedOpen(`compact:${id}`, false);
  const auto = compaction?.trigger === "auto";
  const pre = compaction?.pre_tokens;
  return (
    <>
      <div className="chat-meta chat-compact">
        <span />
        {auto ? t.chat.compactAuto : t.chat.compact}
        {pre ? <small className="chat-meta-sub">{t.chat.compactPreTokens(Math.round(pre / 1000))}</small> : null}
        {summary && (
          <button type="button" className="chat-meta-link" aria-expanded={open} onClick={() => setOpen(!open)}>
            {open ? t.chat.compactHideSummary : t.chat.compactViewSummary}
          </button>
        )}
        <span />
      </div>
      {summary && open && <div className="chat-compact-summary chat-md"><ChatMarkdown text={summary} /></div>}
    </>
  );
}

/// 发送失败的回显页脚：标注 + 「重发」「放回输入框」。
function EchoFailedActions({ itemId, actions }: { itemId: string; actions: EchoActions | null }) {
  const t = useT();
  const id = outgoingIdOf(itemId);
  return (
    <>
      <span className="chat-user-note is-warn" role="alert">{deliveryStatusLabel(t, "failed")}</span>
      {actions && id != null && <>
        <button type="button" className="chat-user-action" onClick={() => actions.retry(id)}>{t.chat.echoRetry}</button>
        <button type="button" className="chat-user-action" onClick={() => actions.restore(id)}>{t.chat.echoRestore}</button>
      </>}
    </>
  );
}

/// 未确认送达的出口（手机上也不能只剩「去终端页看看」）。对话窗读过终端画面：这段话还停在
/// CLI 输入框里，就给「提交」替你按一次回车；输入框里没有或认不出，给「放回输入框」。
/// 不给「重发」：CLI 可能已经收下、只是还没轮到（2026-11-17 Kimi 实拍：4 分半后才插进回合），
/// 直接重发会让同一句进两遍，所以 retryOutgoing 对未确认的一律拒绝——按钮列出来点了只会报错。
/// 放回输入框后由用户自己决定要不要再发。
function EchoUncertainActions({ itemId, actions }: { itemId: string; actions: EchoActions | null }) {
  const t = useT();
  const id = outgoingIdOf(itemId);
  if (actions && id != null && actions.stuck.has(id)) {
    return (
      <>
        <span className="chat-user-note is-warn" data-tip={t.chat.echoStuckTip}>{t.chat.echoStuck}</span>
        <button type="button" className="chat-user-action" onClick={() => actions.submit(id)}>{t.chat.echoSubmit}</button>
      </>
    );
  }
  return (
    <>
      <span className="chat-user-note is-warn" data-tip={t.chat.echoUncertainTip}>{deliveryStatusLabel(t, "uncertain")}</span>
      {actions && id != null && (
        <button type="button" className="chat-user-action" onClick={() => actions.restore(id)}>{t.chat.echoRestore}</button>
      )}
    </>
  );
}

/// 默认收起、开合按会话记住的 <details>（键见 foldMemory）：Message 里的分支不能直接调 hook。
function RememberedDetails({ memoryKey, className, children }: { memoryKey: string; className: string; children: ReactNode }) {
  return <details className={className} {...useRememberedDetails(memoryKey)}>{children}</details>;
}

/** 用户的一句话：气泡、附图、斜杠命令徽章、页脚（送达状态、复制、撤回、时间）。终端会话经 Message 从 ChatItem 传，
 *  对话会话的新时间线从日志条目的字段直接传。 */
export function UserMessage({ id, text, timestamp, interjected, toAgent }: {
  id: string;
  text: string;
  timestamp: string | null;
  /** 回复中途插进去的话（Claude 的 queued_command）。 */
  interjected?: boolean;
  /** 发给子代理的话：子代理名。 */
  toAgent?: string | null;
}) {
  const t = useT();
  const echoPhase = useContext(EchoPhaseContext).get(id);
  const echoActions = useContext(EchoActionsContext);
  // 不再挂悬停的完整时间浮层：时间已在回合页脚常显，整段正文一悬停就弹日期是噪音（用户要求）。
  const stampDate = timestamp ? new Date(timestamp) : null;
  const timeText = stampDate && !Number.isNaN(stampDate.getTime())
    ? stampDate.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hour12: false })
    : null;
  // 斜杠命令在 transcript 里是一条 XML 包裹的用户消息。渲染成命令徽章 + 可展开输出，
  // 而不是把 <command-name> 这类标签摊在对话里让人自己读。
  const parts = parseUserText(text);
  const { body, images, files } = splitUserText(parts.text);
  if (parts.local) {
    // 只剩免责声明（写给模型的 caveat）的那条：对人零信息量，整条不渲染。
    if (!parts.commands.length && !parts.blocks.length && !parts.crossMessages.length && !parts.text) return null;
    return (
      <article className="chat-message is-user is-command" data-msg-id={id}>
        {parts.commands.map((command, index) => (
          <span className="chat-command" key={`${command.name}-${index}`}>
            <span className="chat-command-icon" aria-hidden="true">
              <Icon glyph={icTerminal} size={12} />
            </span>
            <span className="chat-command-name">{command.name || t.chat.localCommand}</span>
            {command.args && <span className="chat-command-args">{command.args}</span>}
          </span>
        ))}
        {/* 跨会话消息：另一个 Claude 会话发来的话。它是**真的对话内容**，不是机器记录，
            所以默认展开、正文按原样排（对方写的是自然语言，不是 markdown）；只把
            来源标出来，好和用户自己说的话区分开。 */}
        {parts.crossMessages.map((message, index) => (
          <CrossMessageBlock message={message} key={`cross-${index}`} />
        ))}
        {images.length > 0 && <ImageRow images={images} />}
        {body && <UserBubbleText id={id} body={body} />}
        {/* 机器记录一律默认收起、按原文顺序排（命令输出 /cost、/status 能刷一屏；通知是整段
            XML+JSON；兜底的系统记录、hook 反馈同理），一行摘要足够定位，想看细节再展开。
            记忆键按类别各自计数，沿用旧前缀，用户此前展开过的不因改版全部收回。 */}
        {(() => {
          const seen: Record<string, number> = {};
          return parts.blocks.map((block) => {
            const n = (seen[block.kind] = (seen[block.kind] ?? -1) + 1);
            const prefix = { stdout: "cmd", notification: "notify", record: "record", hook: "hook" }[block.kind];
            const label = { stdout: t.chat.commandOutput, notification: t.chat.taskNotification, record: t.chat.systemRecord, hook: t.chat.hookFeedback }[block.kind];
            return (
              <RememberedDetails className="chat-tool chat-command-out" memoryKey={`${prefix}:${id}:${n}`} key={`${prefix}-${n}`}>
                <summary>
                  <span className="chat-tool-name">{label}</span>
                  <span className="chat-tool-summary">{stripAnsi(block.summary)}</span>
                  <span className="chat-tool-chevron">›</span>
                </summary>
                <pre>{stripAnsi(block.body)}</pre>
              </RememberedDetails>
            );
          });
        })()}
      </article>
    );
  }
  // 用户消息保持原文（用户不是在写 markdown，行首 # 变大标题只会失真）。
  // 气泡只包正文；时间与复制在气泡外右下方（Kimi 的用户回合页脚）。
  return (
    // data-msg-id：右侧用户消息导航（UserMessageNav）按它定位、跳转。
    <article className={"chat-message is-user" + (images.length ? " has-images" : "")} data-msg-id={id}>
      {(body || images.length > 0 || files.length > 0) && <UserBubbleText id={id} body={body} images={images} files={files} />}
      {(body || timeText || echoPhase || interjected || toAgent) && <div className="chat-user-foot">
        {/* 来源与送达是这条消息的事实，标在页脚：中途插入解释它为何出现在回复中间；
            未确认是回显超时仍不见落盘，照实说，不悄悄撤掉。 */}
        {interjected && <span className="chat-user-note" data-tip={t.chat.interjectedBadgeTip}>{deliveryStatusLabel(t, "inserted")}</span>}
        {/* 发给子代理的话（Claude Code 里切到子代理视图发的）：正文只在子代理记录里，后端取回挂到主时间线。
            标出去向，不然看着像对主会话说的，后面的回复也对不上（用户实拍 11-11）。 */}
        {toAgent && <span className="chat-user-note" data-tip={t.chat.toAgentBadgeTip}>{t.chat.toAgentBadge(toAgent)}</span>}
        {echoPhase === "uncertain" && <EchoUncertainActions itemId={id} actions={echoActions} />}
        {/* 发出时以为空闲、其实 CLI 还在忙：它把这条收进了队列，照实说「已排队」。 */}
        {echoPhase === "accepted" && <span className="chat-user-note" data-tip={t.chat.echoQueuedTip}>{deliveryStatusLabel(t, "accepted")}</span>}
        {/* 先上屏再发送：写终端期间转一个小圈；没写进去就照实标失败，给重发与放回输入框。 */}
        {echoPhase === "sending" && <span className="chat-user-note is-sending" role="status"><span className="chat-model-spinner" aria-hidden="true" />{deliveryStatusLabel(t, "sending")}</span>}
        {echoPhase === "failed" && <EchoFailedActions itemId={id} actions={echoActions} />}
        {body && <MessageCopyButton text={body} className="chat-turn-copy" />}
        {body && <UndoButton id={id} text={body} />}
        {timeText && <time className="chat-turn-time">{timeText}</time>}
      </div>}
    </article>
  );
}

type MessageProps = {
  item: ChatItem;
  nextStamp?: string | null;
  latest?: boolean;
  compactSummary?: string | null;
  /** 思考块：此刻还在想（见 Transcript）。 */
  live?: boolean;
};

/** 消息级兜底：这一条渲染抛错时只把它换成原文，别的消息照常（ErrorBoundary.tsx）。
 *  正文变了（流式追加）就重试一次；按内容而不是对象比，轮询每次换新对象时不必反复重试、反复报错。 */
export const Message = memo(function Message(props: MessageProps) {
  const { item } = props;
  const resetKey = `${item.id}\u0000${"text" in item && typeof item.text === "string" ? item.text : ""}`;
  // 离开期间的第一条新消息：上方画「新消息」分隔线（newRows.tsx），画在兜底外面，这一条渲染出错也照样有线。
  return (
    <>
      <NewRowsMark id={item.id} />
      <ErrorBoundary scope="message" resetKey={resetKey} fallback={() => <MessageFallback item={props.item} />}>
        <MessageBody {...props} />
      </ErrorBoundary>
    </>
  );
});

/** 消息级兜底（不经 ChatItem 的入口用）：这一条渲染抛错时换成原文 fallbackText；resetText 变了重试一次。 */
export function MessageGuard({ id, resetText, fallbackText, children }: { id: string; resetText: string; fallbackText: string; children: ReactNode }) {
  return (
    <ErrorBoundary scope="message" resetKey={`${id}\u0000${resetText}`} fallback={() => (
      <article className="chat-message" data-msg-id={id}>
        <div className="chat-text chat-md"><PlainMarkdown text={fallbackText} /></div>
      </article>
    )}>
      {children}
    </ErrorBoundary>
  );
}

/** 原文：有正文的取正文，工具调用之类没有正文的把记录本身摊开（排障时也看得到是哪条）。 */
function MessageFallback({ item }: { item: ChatItem }) {
  const raw = "text" in item && typeof item.text === "string" ? item.text : JSON.stringify(item, null, 2);
  return (
    <article className="chat-message" data-msg-id={item.id}>
      <div className="chat-text chat-md"><PlainMarkdown text={raw} /></div>
    </article>
  );
}

function MessageBody({ item, nextStamp = null, latest = false, compactSummary = null, live = false }: MessageProps) {
  const t = useT();
  if (item.type === "user_text") {
    return <UserMessage id={item.id} text={item.text} timestamp={item.timestamp} interjected={item.interjected} toAgent={item.to_agent} />;
  }
  if (item.type === "turn_error") {
    // 回合错误（API Error 等，CC 以 model=<synthetic> 写盘的系统插入文案）：这不是模型
    // 说的话，套错误皮而不是正文皮——红标签一眼可辨故障，原文保留供排查。原文是固定
    // 短句不是 markdown，直接平铺。
    return <TurnErrorCard id={item.id} label={item.label} text={item.text} latest={latest} />;
  }
  if (item.type === "assistant_text" || item.type === "assistant_delta") {
    return <AssistantReply id={item.id} text={item.text} done={item.type === "assistant_text"} />;
  }
  if (item.type === "reasoning" || item.type === "reasoning_delta") {
    // 长推理默认收成**预览**（显示开头几行并渐隐），而不是整段藏起来——既能一眼看到
    // agent 在想什么，又不会让上百行把结论和后续对话挤出屏幕。短的直接摊开，
    // 没必要为几行内容加一次点击。开合定夺在 ReasoningBlock(首挂载一次,流式不翻转)。
    return <ReasoningBlock id={item.id} text={item.text} timestamp={item.timestamp} nextStamp={nextStamp} live={live} />;
  }
  // 工具调用与回执不经这里：时间线把它们交给 ToolActivity（调用行带着自己的回执）。
  // 这里曾留着一套旧样式（终端图标 + 原始工具名、「工具结果」行），与那套并存。
  if (item.type === "tool_use" || item.type === "tool_result") return null;
  if (item.type === "meta" && item.kind.startsWith("handoff:")) {
    // 跨 provider 接续的段间分隔条（kind = "handoff:<目标引擎展示名>"，见 ChatWindow 的
    // prefixItems 组装）：前序段历史内联在上方，分隔条标明从哪一段起换了引擎。
    return <div className="chat-meta"><span />{t.chat.handoffDivider(item.kind.slice("handoff:".length))}<span /></div>;
  }
  // `/clear` 接出来的一段：和上一段之间不带上下文。
  if (item.type === "meta" && item.kind === "context-cleared") {
    return <ClearedDivider />;
  }
  // 复制到其他引擎的新会话：开头那条「请读交接文件」换成一句来历说明，路径原文不上屏。
  if (item.type === "meta" && item.kind === "handoff-copied") {
    return <div className="chat-meta"><span />{t.chat.handoffCopied}<span /></div>;
  }
  // 正在重试：Agent 连不上模型服务、自己在重试（ACP session_info_update 或回复里的重试提示），
  // 不是卡死；标签是累计次数，正文是最近一次原因。
  const notice = item.type === "meta" ? parseNoticeKind(item.kind) : null;
  if (notice !== null) {
    return <NoticeDivider text={notice} />;
  }
  const retry = item.type === "meta" ? parseRetryKind(item.kind) : null;
  if (retry) {
    return <RetryDivider label={retry.label} text={retry.text} />;
  }
  // 答过、撤回的审批和提问：重开会话后留下的记录（卡片已经不能再答）。
  const request = item.type === "meta" ? parseRequestKind(item.kind) : null;
  if (request) return <RequestRecordRow record={request} />;
  // 中断分隔条：CLI 记下的「用户按了 Esc」，标明上方那轮回复是被打断的、不是自然结束。
  if (item.type === "meta" && item.kind === "interrupted") {
    return <InterruptedDivider />;
  }
  // 送达回执在 reduceChatEvents 就滤掉了，走到这里说明有绕过它的来源，不画。
  if (item.type === "prompt_queued") return null;
  return <CompactDivider id={item.id} compaction={item.type === "meta" ? item.compaction : null} summary={compactSummary} />;
}

/** `/clear` 之后的分隔条。 */
export function ClearedDivider() {
  const t = useT();
  return <div className="chat-meta"><span />{t.chat.chatSlashCleared}<span /></div>;
}

/** 普通提示行（Agent 报的提示、读不懂种类的状态），原文照写。 */
export function NoticeDivider({ text }: { text: string }) {
  return <div className="chat-meta"><span />{text}<span /></div>;
}

/** 正在重试：标签是累计次数（认不出数字就不写次数），正文是最近一次原因。 */
export function RetryDivider({ label, text }: { label: string | null; text: string }) {
  const t = useT();
  return <div className="chat-meta is-retry" role="status"><span />{t.chat.retryDivider(label ? Number(label) || null : null, text)}<span /></div>;
}

/** 中断分隔条：上方那轮回复是被打断的。 */
export function InterruptedDivider() {
  const t = useT();
  return <div className="chat-meta"><span />{t.chat.interrupted}<span /></div>;
}

/** AI 的一段正文。写完的长回复（够长、有两个以上小标题）在右上角给目录（ReplyOutline.tsx）；
 *  还在流式输出的不给，免得目录跟着字一起闪。 */
export function AssistantReply({ id, text, done, streaming = !done }: { id: string; text: string; done: boolean; streaming?: boolean }) {
  const body = useRef<HTMLDivElement>(null);
  const headings = useOutline(body, done ? text : "");
  return (
    <article className={"chat-message is-assistant" + (headings.length > 0 ? " has-outline" : "")} data-enter-id={id}>
      {headings.length > 0 && <ReplyOutline headings={headings} />}
      <div className="chat-text chat-md" ref={body}><ChatMarkdown text={text} streaming={streaming} /></div>
    </article>
  );
}
