// 对话时间线登记的行。逐类加：消息、思考、工具与改动；回合、提示行、请求后续各加一项。

import { MessageRow } from "./MessageRow";
import { RowRegistry } from "./registry";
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
  .register("turn", Nothing);
