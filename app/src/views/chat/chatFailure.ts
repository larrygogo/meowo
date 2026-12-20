import { formatBackendError } from "../../i18n/errors";
import type { ChatFailureDto } from "../../generated/contracts/ChatFailureDto";
import type { useT } from "../../i18n";

type Dict = ReturnType<typeof useT>;

/// 对话界面失败的上屏文案：未登录、服务商拒绝按种类写一句人话，后面接 CLI 或服务商原话
/// （如「OpenCode 没接受这条消息：<服务商原话>」）；其余照后端给的一句话。
export function chatFailureText(failure: Pick<ChatFailureDto, "kind" | "message" | "detail">, agentName: string, t: Dict): string {
  if (failure.message.startsWith("delegation/")) return formatBackendError(failure.message, t.locale);
  const detail = failure.detail?.split("\n").map((line) => line.trim()).filter(Boolean).slice(-1)[0];
  const head = failure.kind === "auth"
    ? t.chat.acpFailureAuth(agentName)
    : failure.kind === "provider"
      ? t.chat.acpFailureProvider(agentName)
      : failure.message;
  if (!detail || head.includes(detail)) return head;
  const tail = detail.length > 300 ? detail.slice(0, 300) + "…" : detail;
  return `${head}：${tail}`;
}
