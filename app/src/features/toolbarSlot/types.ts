/// 工具栏插槽的贡献项（D9：用户「头部工具栏这里是一个插槽，参考 vscode 的工具栏插槽一样」）。
/// 对照 VS Code 的 menus 贡献点（editor/title 等）：每项自报 group、group 内的 order 和 when，
/// 插槽只负责排序、过滤、放不下时收进 ⋯；按钮长什么样、点了做什么都归贡献它的功能模块。
/// 和 VS Code 的差别：when 不是表达式字符串，由贡献方按自己的状态算好布尔值传进来——
/// Meowo 没有上下文键服务，也没必要为几颗按钮引一套。
import type { ReactNode } from "react";

/** 所有插槽项（工具栏按钮、菜单型插槽里的菜单项）共有的摆放信息。 */
export type SlotPlacement = {
  /** 同一插槽里唯一。工具栏项会写进可收起外壳的 data-overflow-key。 */
  id: string;
  /** 分组名。组按名字排序（"navigation" 排最前，同 VS Code），名字带数字前缀定先后，如 "1_finish"。 */
  group: string;
  /** 组内先后，小的在前；相同时按贡献的先后。 */
  order: number;
  /** 这一项此刻该不该出现（贡献方算好）。false 时栏上、⋯ 菜单里都没有。 */
  when: boolean;
};

/** 收进 ⋯ 菜单后的一行（标题栏 ⋯ 菜单 ChatTitleMenu 按这个画，见 TitleMenus）。 */
export type SlotMenuItem = {
  key: string;
  /** 菜单行的 data-overflow，缺省是贡献项的 id（「打开方式」展开成多行时每行都是 "open"）。 */
  group: string;
  label: string;
  icon: ReactNode;
  onClick: () => void;
  /** 开关类（终端、改动、会话信息）在菜单里也标出当前开着没有。 */
  checked?: boolean;
};

/** 纯信息的收纳档：放不下时先于功能按钮收、不进菜单（见 fit.planSlot）。
 *  - hide：收起时 selector 命中的元素退出排版流，省下它的宽度加父级 column-gap。带这种档的项总包量宽外壳。
 *  - label：永不收的项整体收成图标形态（如「结束会话」），省下「带字宽 - 图标宽」；host 认出这一项的根元素，
 *    label 是要收掉的字样。 */
export type SlotCompactPart =
  | { step: string; selector: string }
  | { step: string; host: string; label: string };

export type ToolbarItem = SlotPlacement & {
  /** 放不下时的收起优先级：数字越小越先进 ⋯；null 表示永不收（没有 selector 型信息档时不包外壳，
   *  直接渲染 render 的结果，见 ToolbarSlot.slotWrapped）。 */
  collapse: number | null;
  /** 这一项身上的纯信息档。 */
  compact?: readonly SlotCompactPart[];
  /** 栏上的形态。 */
  render: () => ReactNode;
  /** 收进 ⋯ 时的菜单行；可以是多行（「打开方式」收起后每个编辑器一行），也可以没有（「标记完成」
   *  菜单里本来就有同款动作）。只在收起时才调用。 */
  menu?: () => readonly (Omit<SlotMenuItem, "group"> & { group?: string })[];
};
