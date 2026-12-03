// 对话时间线登记的行：消息、思考、工具与改动、提示行、计划、请求。加一类内容只在这里多一项。

import { MessageRow } from "./MessageRow";
import { NoticeRow, PlanRow } from "./NoticeRow";
import { RowRegistry } from "./registry";
import { RequestRow } from "./RequestRow";
import { ThinkingRow } from "./ThinkingRow";
import { ToolRow } from "./ToolRow";

/** 回合行只界定回合，自己不占一行（回合层在时间线外层处理）。 */
const Nothing = () => null;

export const chatRows = new RowRegistry()
  .register("message:user", MessageRow)
  .register("message:assistant", MessageRow)
  .register("message:reasoning", ThinkingRow)
  .register("tool_call", ToolRow)
  .register("diff", ToolRow)
  // 提示行按 presentation 细分：计划单独一种，其余（重试、出错、中断、压缩）共用分隔条/出错卡。
  .register("status", NoticeRow)
  .register("status:plan", PlanRow)
  .register("request", RequestRow)
  .register("turn", Nothing);
