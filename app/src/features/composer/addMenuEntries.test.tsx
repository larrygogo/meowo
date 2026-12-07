// 「+」菜单是菜单型插槽（D9，对应 VS Code 的 submenu）：菜单行由功能贡献，AddMenu 按 group → order 排。
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { zh } from "../../i18n/zh";
import { AddMenu } from "../../views/chat/AddMenu";
import { addCommandEntry, addFilesEntry, addMentionEntry } from "./addMenuEntries";

const t = zh as never;

afterEach(cleanup);

describe("「+」菜单是菜单型插槽", () => {
  it("菜单行按 group → order 排（文件、命令、提及），与贡献先后无关；命令置灰带原因", () => {
    render(<AddMenu phone={false} entries={[
      addMentionEntry(t, { available: true, run: () => {} }),
      addCommandEntry(t, { available: true, blocked: true, run: () => {} }),
      addFilesEntry(t, () => {}),
    ]} />);
    fireEvent.click(screen.getByRole("button", { name: zh.chat.addMenu }));
    const rows = screen.getAllByRole("menuitem");
    expect(rows.map((row) => row.getAttribute("aria-label"))).toEqual([zh.chat.addFiles, zh.chat.addCommand, zh.chat.addMention]);
    expect((rows[1] as HTMLButtonElement).disabled).toBe(true);
    expect(rows[1].getAttribute("title")).toBe(zh.chat.addCommandBlocked);
  });

  it("只剩「添加文件」一行时退回一点即选的「+」（名字是「附件」）", () => {
    const onFiles = vi.fn();
    render(<AddMenu phone={false} entries={[
      addFilesEntry(t, onFiles),
      addCommandEntry(t, { available: false, blocked: false, run: () => {} }),
      addMentionEntry(t, { available: false, run: () => {} }),
    ]} />);
    const btn = screen.getByRole("button", { name: zh.chat.attach });
    expect(btn.getAttribute("aria-haspopup")).toBeNull();
    fireEvent.click(btn);
    expect(onFiles).toHaveBeenCalledTimes(1);
  });
});
