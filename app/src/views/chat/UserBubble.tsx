// 用户气泡：附图、正文、文件卡，以及气泡下方的引用小框。从 Message.tsx 拆出，只管「用户发的那一条」怎么摆。
import { useEffect, useMemo, useRef, useState } from "react";
import { useT } from "../../i18n";
import { revealTerminalPath } from "../../api";
import { remoteUi } from "../../remoteMode";
import { Icon } from "../../icons/Icon";
import { fileKindIcon } from "./FileCard";
import { useRememberedOpen } from "./foldMemory";
import { findQuoteSource, revealQuoteSource, splitUserQuotes } from "./QuoteSelection";
import { ImageRef } from "./Message";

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
export function UserBubbleText({ id, body, images = [], files = [] }: {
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
