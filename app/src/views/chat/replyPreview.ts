// 手机会话列表卡的「最后一句回复」预览：把 last_ai_text（后端已截到 200 字）压成一段纯文字。
// 为什么要自己清洗：卡片上只给两行，原文里的 ``` 围栏、**加粗**、列表符号、链接语法会直接
// 占掉可读字数，看起来像乱码；换行也得压成空格，否则第一行就被一个短标题行吃掉。
// 不渲染 Markdown：列表卡要的是「它最后说了什么」的一瞥，不是排版。

const PUNCT_END = /[。！？；：，、…—.!?;:,)）」』"'”’]$/;
const CJK_PUNCT_END = /[。！？；：，、…—）」』”’]$/;
const CJK_END = /[　-鿿＀-￯]$/;
const CJK_START = /^[　-鿿＀-￯]/;

/** 清洗成单行纯文字；清完是空串就返回 null，调用方据此整行不渲染。 */
export function replyPreviewText(raw: string | null | undefined): string | null {
  if (!raw) return null;
  const text = raw
    // 代码围栏行本身（```ts / ~~~）没有内容，整行去掉；围栏里的代码保留成普通文字。
    .replace(/^\s*(```|~~~)[^\n]*$/gm, " ")
    // 图片 ![alt](url) 只留 alt；链接 [文字](url) 只留文字。
    .replace(/!\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
    // 行首块级记号：标题井号、引用、列表符号、有序号、任务框。标题行尾记一个冒号：
    // 压成一行后「结论」和下一句正文之间得有个断处（截图里出现过「结论 重复扣款来自…」）。
    .replace(/^[ \t]{0,3}#{1,6}[ \t]+(.*?)[ \t]*$/gm, (_, title: string) => title ? `${title}${PUNCT_END.test(title) ? "" : CJK_END.test(title) ? "：" : ":"}` : "")
    .replace(/^\s*>+\s?/gm, "")
    .replace(/^\s*(?:[-*+]|\d+[.)])\s+(?:\[[ xX]\]\s+)?/gm, "")
    // 分隔线（--- / *** / ___）整行去掉。
    .replace(/^\s*([-*_])(?:\s*\1){2,}\s*$/gm, " ")
    // 行内强调与代码：成对的 ** __ ~~ * _ ` 去掉记号留文字。单个 _ 只在词边界上认，
    // 免得把 snake_case 标识符里的下划线吃掉。
    .replace(/(\*\*|__|~~)(.+?)\1/g, "$2")
    .replace(/\*(?!\s)([^*\n]+?)\*/g, "$1")
    .replace(/(^|[^\w])_(?!\s)([^_\n]+?)_(?!\w)/g, "$1$2")
    .replace(/`+([^`\n]+?)`+/g, "$1")
    // 表格竖线换成空格（只吃同一行的空白，换行留给下面判断断句）。
    .replace(/[ \t]*\|[ \t]*/g, " ");
  // 换行压成一行：上一行没以标点收尾时补一个逗号，不然两句话首尾相接读不出断句。
  const lines = text.split("\n").map((line) => line.replace(/\s+/g, " ").trim()).filter(Boolean);
  let out = "";
  for (const line of lines) {
    if (!out) { out = line; continue; }
    if (PUNCT_END.test(out)) out += CJK_PUNCT_END.test(out) ? line : ` ${line}`;
    // 任一侧是中文就用全角逗号（「npm ci，缓存目录…」），两侧都是西文才用半角。
    else out += CJK_END.test(out) || CJK_START.test(line) ? `，${line}` : `, ${line}`;
  }
  return out || null;
}
