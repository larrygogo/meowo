/// 标题栏这个插槽实例的收纳规则：放不下的功能按钮收进标题 ⋯ 菜单。
/// 算法本身在通用插槽 features/toolbarSlot/fit（按贡献项 id 和 collapse 算）；这里是标题栏独有的部分：
/// 各项的收起先后表、纯信息档的先后、标题区怎么量、⋯ 菜单的上下文。
///
/// 为什么有溢出规则：此前窄窗靠 styles.css 的 @container chat-bar 直接 display:none
/// 收掉「打开方式」「PR」「改动」，菜单里却没有对应入口，拉窄窗口就丢功能（调研 sys8/c8：
/// 620 宽开着面板时「终端」「侧边面板」还被面板盖住）。现在标题栏和 ⋯ 菜单读同一份收起结果，
/// 一项要么在栏上、要么在菜单里，不会两头都没有。纯信息（PR 状态字、分支名、项目名、
/// 「结束会话」的字样）排在功能之前收，同样按实测宽度算（fit.planSlot），只是不进菜单。
import { createContext } from "react";
import type { SlotMenuItem } from "../toolbarSlot/types";
import type { MeasureTitle } from "../toolbarSlot/useSlotOverflow";

export type TitleOverflowKey = "pr" | "memory" | "open" | "git" | "terminal" | "info" | "archive";

/** 放不下时先收谁：排在前面的先进 ⋯。PR、打开方式最先收（PR 在改动页看得到，打开方式菜单里
 *  整组都有）；改动数留到最后（它是改动页的入口，原 CSS 档位也是最后才收）。
 *  记忆紧跟 PR：只读、低频，收进 ⋯ 后点菜单行照样弹出。
 *  「标记完成」收起后不另加菜单项：菜单里本来就有「标记完成 / 恢复进行中」。
 *  「结束会话」和面板开关不在表里，永远留在栏上（贡献项 collapse=null）。
 *  各贡献项的 collapse 取自这张表（titleCollapse），收起先后集中在这里一眼看全。 */
export const TITLE_OVERFLOW_ORDER: readonly TitleOverflowKey[] = ["pr", "memory", "open", "info", "terminal", "archive", "git"];

/** 贡献项的 collapse：在 TITLE_OVERFLOW_ORDER 里的名次（从 1 起，越小越先收）。 */
export function titleCollapse(key: TitleOverflowKey): number {
  return TITLE_OVERFLOW_ORDER.indexOf(key) + 1;
}

/* 为什么按实测宽度收（fitSlot），不再用写死的门限（原 {pr:640, open:520, 其余:400}）：门限不乘 --cc-ui、
 * 不分中英文，做空审查实测 800/1100/1200 宽开面板、1440 宽缩放 124%/150% 时按钮出界压在面板下，
 * 标题被挤成一两个字（A-20261111-ui-spec #24，redteam p24/p24c）。
 * 手机上「改动」胶囊不收（Git 贡献项 collapse=null，features/changes/titleBarItems）：它是 push/PR/合并的
 * 唯一入口，收起后只剩图标加改动数，约 40px，放得下（调研 m1：393 宽及以下原先整项被收掉，进不去「更改」）。
 * titleOverflow.fit.test 直接拿各功能的贡献项喂 fitSlot / planSlot 钉住这些规则，这里不再留换算副本（D10）。 */

/** 纯信息的收纳档：放不下时先收谁，排在前面的先收。它们不是功能（点不点都不丢入口），
 *  所以排在所有功能按钮之前收，也不进 ⋯ 菜单：PR 状态字与领先/落后数、分支名在改动页都看得到，
 *  项目名在侧栏分组上，「结束会话」收成图标后名字还在提示和读屏名里。
 *  为什么从 CSS 容器查询搬到这里：原来是 @container chat-bar 的 900 / 760 / 400 三个固定门限，
 *  不看栏上实际摆了什么、也不乘界面缩放。实拍 1280 宽开面板带 PR 时标题栏 792px，刚好在 760 以上，
 *  一样没收，标题只剩 69px 而分支名占 94px；150% 缩放的 620 窗标题栏 553px 进不了 400 那档，
 *  标题只剩 3 个字而「结束会话」四个字占 71px。
 *  每一档对应栏上哪些元素由贡献项声明（ToolbarItem.compact），项目名一档由标题区的量法（measureTitleArea）给出。 */
export type TitleCompactKey = "prState" | "branch" | "project" | "endLabel";
// 顺序：「结束会话」字样最先收——收成图标后入口和名字都还在，丢的只是四个字；项目名最后收——它是
// 「这是哪个仓库的会话」的上下文，比分支名、PR 状态更常用来认会话（2026-11-12 主会话定，
// 子代理初版把项目名排在结束会话字样之前，英文 1280 开面板时 web-app 收了而 End session 还在）。
export const TITLE_COMPACT_ORDER: readonly TitleCompactKey[] = ["endLabel", "prState", "branch", "project"];

/** 标题文字最多按这么多 em 去争位置：再长的标题省略也读得出是哪个会话，
 *  不该为它在两千像素宽的栏上把分支名收掉。项目名同理，它本来就被 CSS 封顶在标题区的 30%。 */
export const TITLE_WANT_EM = 16;
export const PROJECT_WANT_EM = 8;

/** 标题区（.chat-title-menu）的量法：保底宽取 CSS 的 min-width；完整显示要的宽按标题、项目名的整段文字算
 *  （各自封顶 TITLE_WANT_EM / PROJECT_WANT_EM）；项目名与分隔符是「project」档省下的宽度。 */
export const measureTitleArea: MeasureTitle = (child, gapOf) => {
  if (!child.classList.contains("chat-title-menu")) return null;
  const widthOf = (el: Element) => el.getBoundingClientRect().width;
  const min = parseFloat(getComputedStyle(child).minWidth) || 0;
  const savings: { step: TitleCompactKey; saving: number }[] = [];
  let want = 0;
  const trigger = child.querySelector<HTMLElement>(":scope > .chat-title-trigger");
  if (trigger) {
    // 远程宽屏的标题包在 .chat-title-trigger 内（.chat-title-line + .chat-title-sub），直接遍历 child.children 会算出 0。
    const line = trigger.querySelector<HTMLElement>(".chat-title-line");
    const sub = trigger.querySelector<HTMLElement>(".chat-title-sub");
    const triggerStyle = getComputedStyle(trigger);
    const pad = (parseFloat(triggerStyle.paddingLeft) || 0) + (parseFloat(triggerStyle.paddingRight) || 0);
    const triggerGap = gapOf(trigger);
    let lineWant = 0;
    if (line) {
      const lineGap = gapOf(line);
      let lc = 0;
      for (const part of Array.from(line.children) as HTMLElement[]) {
        const em = parseFloat(getComputedStyle(part).fontSize) || 0;
        const w = part.classList.contains("chat-title") ? Math.min(part.scrollWidth + 1, TITLE_WANT_EM * em)
          : part.classList.contains("chat-title-agent") ? widthOf(part) : 0;
        if (!(w > 0)) continue;
        lineWant += w + (lc++ > 0 ? lineGap : 0);
      }
    }
    let subWant = 0;
    if (sub) {
      const subEm = parseFloat(getComputedStyle(sub).fontSize) || 0;
      const subPad = parseFloat(getComputedStyle(sub).paddingLeft) || 0;
      subWant = Math.min(sub.scrollWidth + 1, PROJECT_WANT_EM * subEm + subPad);
    }
    want = pad + lineWant + (subWant > 0 ? triggerGap + subWant : 0);
  } else {
    const gap = gapOf(child);
    let count = 0;
    for (const part of Array.from(child.children) as HTMLElement[]) {
      const cls = part.classList;
      const em = parseFloat(getComputedStyle(part).fontSize) || 0;
      // scrollWidth 是整段文字的宽度，省略、收起都不影响；取整有 1px 误差，补上免得标题差半个像素出省略号。
      const w = cls.contains("chat-title") ? Math.min(part.scrollWidth + 1, TITLE_WANT_EM * em)
        : cls.contains("chat-title-project") ? Math.min(part.scrollWidth + 1, PROJECT_WANT_EM * em)
        : cls.contains("chat-title-sep") || cls.contains("chat-title-agent") || cls.contains("chat-title-btn") ? widthOf(part)
        : 0;
      if (!(w > 0)) continue;
      want += w + (count++ > 0 ? gap : 0);
      if (cls.contains("chat-title-project") || cls.contains("chat-title-sep")) savings.push({ step: "project", saving: w + gap });
    }
  }
  return { min, want, savings };
};

/** 标题栏把收起的项（SlotMenuItem）放进来，标题 ⋯ 菜单（ChatTitleMenu）读出来排在最前。 */
export type TitleOverflowItem = SlotMenuItem;
export const TitleOverflowContext = createContext<TitleOverflowItem[]>([]);
