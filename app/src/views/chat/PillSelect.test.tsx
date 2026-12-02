import { afterEach, describe, expect, it } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import { PillSelect } from "./PillSelect";

afterEach(cleanup);

const shield = (name: string) => <svg data-icon={name} />;

describe("PillSelect 胶囊上的图标", () => {
  it("传了胶囊图标时，不再叠选中项自带的图标（新建会话页权限胶囊曾并排两个盾牌）", () => {
    render(
      <PillSelect
        value="bypass"
        label="权限"
        icon={shield("trigger")}
        options={[
          { value: "default", label: "请求批准", icon: shield("default") },
          { value: "bypass", label: "完全访问", icon: shield("bypass") },
        ]}
        onChange={() => {}}
      />,
    );
    const button = screen.getByRole("button", { name: "权限" });
    expect([...button.querySelectorAll("[data-icon]")].map((el) => el.getAttribute("data-icon"))).toEqual(["trigger"]);
  });

  it("没传胶囊图标时，照旧显示选中项的图标（Agent 选择胶囊靠它显示 logo）", () => {
    render(
      <PillSelect
        value="claude"
        label="Agent"
        variant="model"
        options={[{ value: "claude", label: "Claude Code", icon: shield("claude") }]}
        onChange={() => {}}
      />,
    );
    const button = screen.getByRole("button", { name: "Agent" });
    expect([...button.querySelectorAll("[data-icon]")].map((el) => el.getAttribute("data-icon"))).toEqual(["claude"]);
  });
});
