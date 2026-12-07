/// 标题栏贡献：「用编辑器打开」会话目录（宿主执行类，远程隐藏）。收进 ⋯ 时展开成每个编辑器一行。
/// 归「打开方式」这个功能（D10：贡献方自己产出 ToolbarItem[]，由 ChatWindow 汇总交给标题栏，标题栏不认识贡献者）。
import { useT } from "../../i18n";
import { remoteUi } from "../../remoteMode";
import { OpenerIcon, OpenInEditor, useFolderOpeners } from "../../views/chat/TitleBarTools";
import { titleCollapse } from "../titleBar/titleOverflow";
import type { ToolbarItem } from "../toolbarSlot/types";

export function useOpenWithTitleItems({ cwd, onError }: { cwd: string | null; onError: (message: string) => void }): ToolbarItem[] {
  const t = useT();
  const openers = useFolderOpeners(cwd ?? "", onError);
  return [{
    id: "open",
    group: "2_open",
    order: 10,
    when: !remoteUi() && !!cwd,
    collapse: titleCollapse("open"),
    render: () => cwd && <OpenInEditor cwd={cwd} onError={onError} openers={openers} />,
    menu: () => openers.options.map((option) => ({
      key: `open:${option.id}`, label: t.chat.openWith(option.name), icon: <OpenerIcon opener={option} />, onClick: () => openers.pick(option.id),
    })),
  }];
}
