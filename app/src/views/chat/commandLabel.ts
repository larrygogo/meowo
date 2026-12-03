// 工具行上命令的显示文字：去掉开头切到工作目录的那一步（`cd <目录> &&` / `cd /d <目录> &&` / `Set-Location <目录>;`）。
// Agent 习惯每条命令前先 cd 到工作区，行上一截就只剩一串路径、真正跑的命令被省略号吃掉
// （2026-12-03 reverse-bot-gui 实拍：三条命令都只看得到 `cd /c/Users/…/reverse-bot-gui-login-fail-output && gre…`）。
// 只改行上的显示：展开区、悬停提示、复制、导出仍是完整命令。

const LEADING_CD = /^\s*(?:cd(?:\s+\/d)?|Set-Location|pushd)\s+(?:"[^"]*"|'[^']*'|[^\s;&|]+)\s*(?:&&|;)\s*/i;

export function commandLabel(command: string): string {
  const rest = command.replace(LEADING_CD, "");
  return rest.trim() ? rest : command;
}
