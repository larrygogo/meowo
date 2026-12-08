/**
 * 标题栏菜单（从 ChatWindow.tsx 原样搬出，行为不变）：
 * - ChatTitleMenu：标题胶囊 + 会话动作菜单（置顶/打开目录/重命名/分叉/归档）。
 * 原标题栏任务进度入口（ChatTodoMenu）已按用户要求取消：待办走底部停靠栏，子任务在对话流里。
 */
import { useContext, useState, type ReactNode } from "react";
import { SheetOnPhone } from "./BottomSheet";
import { openProjectDir } from "../../api";
import { TitleOverflowContext } from "../../features/titleBar/titleOverflow";
import { remoteUi } from "../../remoteMode";
import { useRemotePhone } from "./useMediaQuery";
import { useT } from "../../i18n";
import { useMenuPopup } from "../menu";
import { ArchiveIcon, CheckIcon, TopIcon } from "../sticker/icons";

function MoreIcon() {
  return (
    <Icon glyph={icMore} size={16} />
  );
}
import { agentAssets, tintStyle } from "../../providers";
import { folderName } from "../../paths";
import { Icon } from "../../icons/Icon";
import { icCopy, icGitBranch, icText, icTextSize } from "../../icons/glyphs.chat";
import { ChatTextSizeSheet } from "../../mobile/TextSizeSheet";
import { icDownload, icFolder, icMore, icPencil, icSearch, icTerminal } from "../../icons/glyphs";
import { busyProps } from "../../busyButton";

/** 标题胶囊 + 会话动作菜单（Kimi 式）：标题本身是触发钮（▾），置顶/打开目录/重命名/
 *  归档都收进菜单——标题栏只留「正在看哪条 + 状态 + 视图切换」。重命名走独立 modal
 *  （onRename 只负责打开它）。 */
export function ChatTitleMenu({ title, provider, cwd, archived, archiving, starred, onToggleStar, onRename, onFork, forkDisabled, onCopyResume, onCopyConversation, onCopyFinalAnswer, onExportConversation, onToggleArchived, archiveDisabledReason, onSearch, subtitle, t }: {
  title: string;
  provider: string;
  cwd: string | null;
  archived: boolean;
  archiving: boolean;
  starred: boolean;
  onToggleStar: () => void;
  onRename: () => void;
  /** 分叉会话（对照 Kimi 会话菜单）：该 agent 声明了原生分叉才给。 */
  onFork?: () => void;
  /** 运行中置灰：回合进行到一半，分出去的上下文是残缺的。 */
  forkDisabled?: boolean;
  /** 复制在终端里恢复本会话的命令（对照 Kimi「复制 Session ID」）。该 agent 不支持恢复时不给。 */
  onCopyResume?: () => void;
  /** 复制整段对话为 Markdown / 只复制最后一条回答（对照 Kimi 会话菜单）。没有可复制的内容时不传。 */
  onCopyConversation?: () => void;
  onCopyFinalAnswer?: () => void;
  /** 导出会话为 .md 文件（对照 Kimi「导出会话」）；宿主执行类，远程不传。 */
  onExportConversation?: () => void;
  onToggleArchived: () => void;
  /** 有值时「标记完成 / 恢复进行中」置灰，悬停说明原因（目录已删的会话不能放回进行中）。 */
  archiveDisabledReason?: string;
  /** 在对话中搜索。桌面另有 Ctrl+Shift+F，手机没有快捷键也没有命令面板，这里是唯一入口。 */
  onSearch?: () => void;
  /** 手机标题下面那行小字：项目 · 分支（桌面的项目名在面包屑里，不用它）。 */
  subtitle?: ReactNode;
  t: ReturnType<typeof useT>;
}) {
  const phone = useRemotePhone();
  const { open, setOpen, pos, ref, btnRef, menuRef, toggle, onKeyDown } = useMenuPopup({ align: "left" });
  const overflow = useContext(TitleOverflowContext);
  const [textSizeOpen, setTextSizeOpen] = useState(false);
  const { Icon: AgentIcon } = agentAssets(provider);
  // 先收菜单再执行动作：动作可能弹确认/切会话，菜单不该压在那些之上。
  const pick = (action: () => void) => { setOpen(false); btnRef.current?.focus(); action(); };
  return (
    <div className={"dd chat-title-menu" + (phone ? " is-phone" : "")} ref={ref} onKeyDown={onKeyDown}>
      {phone ? (
        /* 手机：标题块居中两行（标题 + 项目 · 分支），整块就是会话菜单的触发钮——做法取自 Orca 手机端
           会话页顶栏（点标题出当前会话的操作）。⋯ 小钮在手机上点不准，也挤标题宽度，不单放。 */
        <button ref={btnRef} type="button" className="chat-title-trigger" aria-label={`${title} · ${t.chat.sessionActions}`} aria-haspopup="menu" aria-expanded={open} onClick={toggle}>
          <span className="chat-title-line">
            <span className="chat-title-agent" style={tintStyle(provider, true)} aria-hidden="true"><AgentIcon /></span>
            <span className="chat-title">{title}</span>
          </span>
          {subtitle && <span className="chat-title-sub">{subtitle}</span>}
        </button>
      ) : <>
        {/* 「项目 / 标题 ⋯」面包屑（对照 Kimi 标题栏）：标题与项目都是拖窗区，动作收在 ⋯ 里。
            前面留一枚 agent 小图标：Meowo 托管多家 CLI，正在跟谁说话要一眼可见（Kimi 只有一家）。 */}
        <span className="chat-title-agent" style={tintStyle(provider, true)} aria-hidden="true" data-tauri-drag-region><AgentIcon /></span>
        {cwd && <>
          <span className="chat-title-project" data-tip={cwd} data-tauri-drag-region>{folderName(cwd)}</span>
          <span className="chat-title-sep" aria-hidden="true" data-tauri-drag-region>/</span>
        </>}
        <span className="chat-title" data-tauri-drag-region>{title}</span>
        <button ref={btnRef} type="button" className="chat-title-btn" aria-label={t.chat.sessionActions} data-tip={t.chat.sessionActions} aria-haspopup="menu" aria-expanded={open} onClick={toggle}>
          <MoreIcon />
        </button>
      </>}
      {open && (
        /* 不铺 pos.width：菜单宽随内容（.dd .dd-menu 的 min-width: max-content），
           只沿用左对齐与视口钳制。 */
        // 手机上整份会话菜单从底部面板弹出（同输入框的模型 / + 菜单）。
        <SheetOnPhone phone={phone} title={title} onClose={() => setOpen(false)} ownsEscape={false}>
        <div className={phone ? "chat-sheet-list chat-title-actions" : "dd-menu chat-title-actions"} role="menu" ref={menuRef} style={phone ? undefined : { position: "fixed", top: pos.top, bottom: pos.bottom, left: pos.left }}>
          {/* 标题栏放不下而收起的功能（见 titleOverflow），排在最前、和会话动作隔一条线。 */}
          {overflow.map((item) => (
            <button
              key={item.key}
              type="button"
              role={item.checked == null ? "menuitem" : "menuitemcheckbox"}
              aria-checked={item.checked}
              className="dd-item"
              data-overflow={item.group}
              onClick={() => pick(item.onClick)}
            >
              <span className="chat-title-action-ico">{item.icon}</span>
              <span className="dd-label">{item.label}</span>
              {item.checked && <CheckIcon className="dd-check" />}
            </button>
          ))}
          {overflow.length > 0 && <div className="chat-title-actions-sep" role="separator" />}
          <button type="button" role="menuitem" className="dd-item" onClick={() => pick(onToggleStar)}>
            <span className="chat-title-action-ico"><TopIcon /></span>
            <span className="dd-label">{starred ? t.sticker.unstar : t.sticker.star}</span>
          </button>
          {onSearch && (
            <button type="button" role="menuitem" className="dd-item" onClick={() => pick(onSearch)}>
              <span className="chat-title-action-ico">
                <Icon glyph={icSearch} size={14} />
              </span>
              <span className="dd-label">{t.chat.searchTranscript}</span>
            </button>
          )}
          {/* 远程页上看对话的字号只在这台设备调（桌面客户端有界面密度设置），面板里拖动时后面的对话实时变。 */}
          {remoteUi() && (
            <button type="button" role="menuitem" className="dd-item" onClick={() => { setOpen(false); setTextSizeOpen(true); }}>
              <span className="chat-title-action-ico">
                <Icon glyph={icTextSize} size={14} />
              </span>
              <span className="dd-label">{t.remote.textSize}</span>
            </button>
          )}
          {/* open_project_dir 开的是宿主文件管理器,/rpc 拒绝项——远程隐藏(侧栏同款动作同款门控)。 */}
          {/* 「打开方式」收进菜单时已带「用文件资源管理器打开」，同一动作不再列第二遍。 */}
          {cwd && !remoteUi() && !overflow.some((item) => item.group === "open") && (
            // 菜单内刻意用原生 title：TooltipLayer 对 .dd-menu 区域静默（自绘提示会糊在菜单上）。
            <button type="button" role="menuitem" className="dd-item" title={cwd} onClick={() => pick(() => void openProjectDir(cwd).catch(() => {}))}>
              <span className="chat-title-action-ico">
                <Icon glyph={icFolder} size={14} />
              </span>
              <span className="dd-label">{t.sticker.openProjectDir}</span>
            </button>
          )}
          <button type="button" role="menuitem" className="dd-item" onClick={() => pick(onRename)}>
            <span className="chat-title-action-ico">
              <Icon glyph={icPencil} size={14} />
            </span>
            <span className="dd-label">{t.sticker.renameTitle}</span>
          </button>
          {onFork && (
            <button type="button" role="menuitem" className="dd-item" disabled={forkDisabled} title={forkDisabled ? t.chat.forkBusy : t.chat.forkTip} onClick={() => pick(onFork)}>
              <span className="chat-title-action-ico">
                <Icon glyph={icGitBranch} size={14} />
              </span>
              <span className="dd-label">{t.chat.forkSession}</span>
            </button>
          )}
          {onCopyResume && (
            <button type="button" role="menuitem" className="dd-item" title={t.chat.resumeCommandTip} onClick={() => pick(onCopyResume)}>
              <span className="chat-title-action-ico">
                <Icon glyph={icTerminal} size={14} />
              </span>
              <span className="dd-label">{t.chat.copyResumeCommand}</span>
            </button>
          )}
          {onCopyConversation && (
            <button type="button" role="menuitem" className="dd-item" onClick={() => pick(onCopyConversation)}>
              <span className="chat-title-action-ico">
                <Icon glyph={icCopy} size={14} />
              </span>
              <span className="dd-label">{t.chat.copyConversation}</span>
            </button>
          )}
          {onCopyFinalAnswer && (
            <button type="button" role="menuitem" className="dd-item" onClick={() => pick(onCopyFinalAnswer)}>
              <span className="chat-title-action-ico">
                <Icon glyph={icText} size={14} />
              </span>
              <span className="dd-label">{t.chat.copyFinalAnswer}</span>
            </button>
          )}
          {onExportConversation && (
            <button type="button" role="menuitem" className="dd-item" onClick={() => pick(onExportConversation)}>
              <span className="chat-title-action-ico">
                <Icon glyph={icDownload} size={14} />
              </span>
              <span className="dd-label">{t.chat.exportConversation}</span>
            </button>
          )}
          <button type="button" role="menuitem" className="dd-item" title={archiveDisabledReason} disabled={archiveDisabledReason != null} {...(archiveDisabledReason == null ? busyProps(archiving, () => pick(onToggleArchived)) : {})}>
            <span className="chat-title-action-ico"><ArchiveIcon archived={archived} /></span>
            <span className="dd-label">{archived ? t.sticker.unarchive : t.sticker.archive}</span>
          </button>
        </div>
        </SheetOnPhone>
      )}
      {textSizeOpen && <ChatTextSizeSheet onClose={() => setTextSizeOpen(false)} />}
    </div>
  );
}

/** 首读回来之前的标题占位：与 ChatTitleMenu 同一套版式（agent 图标 + 标题 + 项目名），
 *  数据取自会话列表已知的信息。不可点——菜单里的动作要等会话数据到了才有意义。 */
export function ChatTitlePlaceholder({ title, provider, cwd, phone }: { title: string; provider: string; cwd: string | null; phone?: boolean }) {
  const remotePhone = useRemotePhone();
  const isPhone = phone ?? remotePhone;
  const { Icon: AgentIcon } = agentAssets(provider);
  if (isPhone) {
    return (
      <div className="dd chat-title-menu is-phone" aria-busy="true">
        <div className="chat-title-trigger">
          <span className="chat-title-line">
            <span className="chat-title-agent" style={tintStyle(provider, true)} aria-hidden="true"><AgentIcon /></span>
            <span className="chat-title">{title}</span>
          </span>
          {cwd && <span className="chat-title-sub">{folderName(cwd)}</span>}
        </div>
      </div>
    );
  }
  return (
    <div className="dd chat-title-menu" aria-busy="true" data-tauri-drag-region>
      <span className="chat-title-agent" style={tintStyle(provider, true)} aria-hidden="true" data-tauri-drag-region><AgentIcon /></span>
      {cwd && <>
        <span className="chat-title-project" data-tip={cwd} data-tauri-drag-region>{folderName(cwd)}</span>
        <span className="chat-title-sep" aria-hidden="true" data-tauri-drag-region>/</span>
      </>}
      <span className="chat-title" data-tauri-drag-region>{title}</span>
      <span className="chat-title-btn is-placeholder" aria-hidden="true"><MoreIcon /></span>
    </div>
  );
}
