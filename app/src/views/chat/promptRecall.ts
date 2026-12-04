import { isHandoffInjectedPrompt } from "./historyMeta";
import { parseUserText } from "./localCommand";
import { splitUserText } from "./Message";

/** ↑ 取回历史时，一条用户消息原文要回到输入框的那段；不该召回时返回空串。终端会话（ChatWindow）与
 *  对话会话（chatsession/journalFacts）共用这一份：曾各抄一份，对话会话那份把路径分隔正则抄丢了反斜杠，
 *  Windows 上纯图片消息召回成整条路径（redteam-f6-3）。
 *
 *  召回的是「要再编辑的正文」，不是落盘原文：附件指令头、[Image: source: …] 路径原文塞回输入框既脏又会
 *  二次误发。与气泡渲染同一条链路（parseUserText → splitUserText），口径不漂移。纯图片消息正文为空时退回
 *  文件名占位，路径任何形式都不进输入框（同 Message 的「路径不上屏」纪律）。交接时注入的提示不算。 */
export function promptRecallText(text: string): string {
  if (isHandoffInjectedPrompt(text)) return "";
  const { body, images, files } = splitUserText(parseUserText(text).text);
  if (body) return body;
  return [...images, ...files].map((image) => image.path.split(/[\\/]/).pop() ?? "").filter(Boolean).join(" ");
}
