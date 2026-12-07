/// 标题栏贡献：「用编辑器打开」会话目录（宿主执行类，远程隐藏）。收进 ⋯ 时展开成每个编辑器一行。
import type { useT } from "../../../i18n";
import { remoteUi } from "../../../remoteMode";
import { OpenerIcon, OpenInEditor, useFolderOpeners } from "../../../views/chat/TitleBarTools";
import type { ToolbarItem } from "../../toolbarSlot/types";
import { titleCollapse } from "../titleOverflow";

type T = ReturnType<typeof useT>;

export function useOpenWithTitleItem({ cwd, onError, t }: { cwd: string | null; onError: (message: string) => void; t: T }): ToolbarItem {
  const openers = useFolderOpeners(cwd ?? "", onError);
  return {
    id: "open",
    group: "2_open",
    order: 10,
    when: !remoteUi() && !!cwd,
    collapse: titleCollapse("open"),
    render: () => cwd && <OpenInEditor cwd={cwd} onError={onError} openers={openers} />,
    menu: () => openers.options.map((option) => ({
      key: `open:${option.id}`, label: t.chat.openWith(option.name), icon: <OpenerIcon opener={option} />, onClick: () => openers.pick(option.id),
    })),
  };
}
