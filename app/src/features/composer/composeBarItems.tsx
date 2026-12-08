/// 输入框底栏贡献：最左的「+」（菜单行本身也是插槽，见 addMenuEntries）。
import { AddMenu } from "../../views/chat/AddMenu";
import type { ToolbarItem } from "../toolbarSlot/types";
import type { AddMenuEntry } from "./addMenuEntries";

export function addMenuComposeItem({ phone, disabled, entries }: { phone: boolean; disabled: boolean; entries: readonly AddMenuEntry[] }): ToolbarItem {
  return {
    id: "add",
    group: "1_add",
    order: 10,
    when: true,
    collapse: null,
    render: () => <AddMenu phone={phone} disabled={disabled} entries={entries} />,
  };
}
