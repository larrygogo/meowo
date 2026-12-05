// 测试用：把几个文件夹登记成 Meowo 工作区。D10 起只有登记过的才算工作区（页签、侧栏分组），
// 老用例拿普通路径当工作区，接上这一步后行为与原来一致；名字取原来按路径显示的文件夹名，断言的文字不变。
import { __setWorkspacesForTest, type Workspace } from "../workspaces";
import { folderName } from "../paths";

export function registerWorkspaces(paths: readonly string[]) {
  __setWorkspacesForTest([]);
  const list = paths.map((hub, index) => ({
    hub,
    name: folderName(hub),
    dirs: [{ path: hub, exists: true }],
    createdAt: index + 1,
    hidden: false,
  }) as unknown as Workspace);
  __setWorkspacesForTest(list);
}

/** 工作区页签里某个工作区的那一行：登记的工作区副标题显示「N 个文件夹」，路径只在提示里。 */
export function wsRow(path: string): HTMLElement | null {
  return document.querySelector<HTMLElement>(`.chat-ws-dir-sub[data-tip="${path}"]`);
}
