/// 「+」菜单（AddMenu）的菜单型插槽贡献，相当于 VS Code 的 submenu：菜单里有哪几行、什么顺序、
/// 什么时候出现，由各功能自报（group / order / when），AddMenu 只负责排好画出来。
/// 三行都归输入框：添加文件（附件，useComposerAttachments）、命令（插入「/」走斜杠补全）、
/// 提及（插入「@」走文件补全）。文案、图标、置灰条件逐字搬自原 AddMenu。
import type { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icAt, icPaperclip, icSlash } from "../../icons/glyphs.chat";
import type { SlotPlacement } from "../toolbarSlot/types";

type T = ReturnType<typeof useT>;

export type AddMenuEntry = SlotPlacement & {
  name: string;
  desc: string;
  icon: JSX.Element;
  action: () => void;
  disabled?: boolean;
  /** 置灰时的原因：菜单里用原生 title，也替换说明行。 */
  tip?: string;
  /** 菜单只剩这一行时退回一颗直接执行的「+」，用这个做它的名字（缺省用 name）。 */
  soloLabel?: string;
};

/** 添加文件：恒有。 */
export function addFilesEntry(t: T, onFiles: () => void): AddMenuEntry {
  return {
    id: "files", group: "1_attach", order: 10, when: true,
    name: t.chat.addFiles, desc: t.chat.addFilesDesc, action: onFiles, soloLabel: t.chat.attach,
    icon: <Icon glyph={icPaperclip} size={16} />,
  };
}

/** 命令：插入「/」打开命令补全；该 agent 没有可补全的命令时不出现。斜杠命令只在输入框开头生效：已有内容时置灰。 */
export function addCommandEntry(t: T, { available, blocked, run }: { available: boolean; blocked: boolean; run: () => void }): AddMenuEntry {
  return {
    id: "command", group: "2_insert", order: 10, when: available,
    name: t.chat.addCommand, desc: t.chat.addCommandDesc, action: run,
    disabled: blocked, tip: blocked ? t.chat.addCommandBlocked : undefined,
    icon: <Icon glyph={icSlash} size={16} />,
  };
}

/** 提及：插入「@」打开文件补全；不支持提及时不出现。 */
export function addMentionEntry(t: T, { available, run }: { available: boolean; run: () => void }): AddMenuEntry {
  return {
    id: "mention", group: "2_insert", order: 20, when: available,
    name: t.chat.addMention, desc: t.chat.addMentionDesc, action: run,
    icon: <Icon glyph={icAt} size={16} />,
  };
}
