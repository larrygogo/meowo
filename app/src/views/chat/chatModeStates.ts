import type { AgentModeDto } from "../../generated/contracts/AgentModeDto";

/**
 * 对话界面会话底栏显示的模式：以会话存档为准。对话进程空闲时不写会话记录，记录里的模式会落后于
 * 刚切的档；存档里的选择已由宿主当场切过，或照实提示了下次打开生效。
 *
 * - 只覆盖底栏本来就有的栏（`shown`），不凭存档多出新开关；
 * - 计划开关记在 `work` 栏、却显示在权限栏里的家（权限栏的回显标记里有 `plan`）：计划开着时权限栏显示计划。
 */
export function chatModeStates(
  recorded: readonly AgentModeDto[],
  stored: Readonly<Record<string, string>>,
  shown: readonly string[],
  planShownIn?: string | null,
): AgentModeDto[] {
  const out = recorded.map((mode) => ({ ...mode }));
  const put = (dimension: string, value: string) => {
    const index = out.findIndex((mode) => mode.dimension === dimension);
    if (index >= 0) out[index] = { dimension, value };
    else out.push({ dimension, value });
  };
  for (const dimension of shown) {
    const value = stored[dimension];
    if (value) put(dimension, value);
  }
  if (planShownIn && stored.work === "plan") put(planShownIn, "plan");
  // 计划开着、而且已经显示在权限栏里：宿主上报的 work=plan 不再单独成一颗钮（redteam-8 N7：底栏两颗「计划模式」）。
  // 计划关着时 work 栏照常带值（redteam-9 R3：无条件去掉后，休眠的 Antigravity 会话底栏剩一颗没值的「工作模式」）。
  const planOn = planShownIn && out.some((mode) => mode.dimension === planShownIn && mode.value === "plan");
  return planOn ? out.filter((mode) => !(mode.dimension === "work" && mode.value === "plan")) : out;
}
