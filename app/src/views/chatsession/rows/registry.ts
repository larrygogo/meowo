// 对话时间线的行注册表：日志条目按「行种类」分发给各自的行组件。时间线只负责遍历和分发，
// 加一类条目只在这里多登记一项，不改时间线主干（按条目种类分发取自 Orca native-chat 的做法，MIT）。
//
// 行种类比日志条目种类细一层：消息按角色分（用户 / 回复 / 思考），提示行按 presentation 分
// （重试、出错、中断、压缩、计划……），其余就是条目种类本身。查找时先找细的，没有再找粗的。

import type { ComponentType } from "react";
import type { JournalItem } from "../../../generated/contracts/JournalItem";

export type RowProps = { item: JournalItem; sessionId: number };
export type RowComponent = ComponentType<RowProps>;

export function rowKindOf(item: JournalItem): string {
  const body = item.body;
  if (body.kind === "message") return `message:${body.role}`;
  if (body.kind === "status") return `status:${body.presentation}`;
  return body.kind;
}

export class RowRegistry {
  private rows = new Map<string, RowComponent>();

  /** 登记一类行。kind 可以是细种类（`message:user`）或条目种类（`tool_call`）。 */
  register(kind: string, row: RowComponent): this {
    this.rows.set(kind, row);
    return this;
  }

  /** 这条条目用哪个行组件：先细种类，再条目种类；都没登记返回 null（由时间线画占位）。 */
  resolve(item: JournalItem): RowComponent | null {
    return this.rows.get(rowKindOf(item)) ?? this.rows.get(item.body.kind) ?? null;
  }
}
