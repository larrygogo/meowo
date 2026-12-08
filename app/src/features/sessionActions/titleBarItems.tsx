/// 标题栏贡献：收尾两颗（标记完成、结束会话）。动作本身来自 useSessionTitleActions（titleBar.archive / end）。
/// 由 ChatWindow 调 useSessionActionTitleItems 汇总进 ChatTitleBar 的 items（D10：标题栏不认识贡献者）。
/// JSX 逐字搬自 ChatTitleBar，类名、DOM 结构、条件、文案不变。
import { busyProps } from "../../busyButton";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icStopCircle } from "../../icons/glyphs";
import { remoteUi } from "../../remoteMode";
import { ArchiveIcon } from "../../views/sticker/icons";
import { titleCollapse } from "../titleBar/titleOverflow";
import type { ToolbarItem } from "../toolbarSlot/types";

type T = ReturnType<typeof useT>;

type FinishArgs = {
  /** 「标记完成」直达钮；已完成 / 临时会话不给。 */
  archive: { busy: boolean; onClick: () => void } | null;
  /** 「结束会话」；不可结束时不给。 */
  end: { busy: boolean; onClick: () => void } | null;
};

/** 会话操作对标题栏的贡献。 */
export function useSessionActionTitleItems(args: FinishArgs): ToolbarItem[] {
  const t = useT();
  return finishTitleItems({ ...args, t });
}

export function finishTitleItems({ archive, end, t }: FinishArgs & { t: T }): ToolbarItem[] {
  return [
    {
      // 「标记完成」直达钮（对照 Kimi 标题栏的 markSessionDone）：做完一件事就勾掉，
      // 是对话页最高频的收尾动作，不该藏在标题菜单的第二层。「恢复进行中」仍在标题菜单里（低频）。
      // 手机顶栏右侧最多两枚圆钮（结束会话、改动），「标记完成」在标题菜单里本来就有，不再单放。
      // 收起后不另加菜单项（没有 menu）：菜单里本来就有「标记完成 / 恢复进行中」。
      id: "archive",
      group: "1_finish",
      order: 10,
      when: !!archive && !remoteUi(),
      collapse: titleCollapse("archive"),
      render: () => archive && (
        <button
          type="button"
          className="chat-todo-btn chat-archive-btn"
          data-tip={t.sticker.archive}
          aria-label={t.sticker.archive}
          {...busyProps(archive.busy, archive.onClick)}
        >
          {/* 16px 与同排的文件/改动入口图标对齐（菜单里的同款是 13px）。 */}
          <ArchiveIcon archived={false} size={16} />
        </button>
      ),
    },
    {
      // endable 口径:托管 PTY 或进程仍活着的孤儿会话(后端按 pid 杀树兜底),见 ChatHistoryDto。
      // 远程不再隐藏:stop_managed_terminal 已进 /rpc 白名单(remote.rs 头注释记录了放行理由),
      // 确认框在手机上走 window.confirm(transport 的 confirm_dialog 替身)。
      // 永不收；标题显示不全时只留图标（endLabel 档），名字由 aria-label 与提示给出。
      id: "end",
      group: "1_finish",
      order: 20,
      when: !!end,
      collapse: null,
      compact: [{ step: "endLabel", host: ".chat-end", label: ".chat-end-label" }],
      render: () => end && (
        <button
          type="button"
          className="chat-end"
          {...busyProps(end.busy, end.onClick)}
          aria-label={end.busy ? t.chat.terminalStopping : t.chat.endSession}
          data-tip={end.busy ? t.chat.terminalStopping : t.chat.endSession}
        >
          <Icon glyph={icStopCircle} size={16} className="chat-end-ico" />
          <span className="chat-end-label">{end.busy ? t.chat.terminalStopping : t.chat.endSession}</span>
        </button>
      ),
    },
  ];
}
