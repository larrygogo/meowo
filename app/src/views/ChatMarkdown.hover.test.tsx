import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import * as api from "../api";
import { ChatMarkdown } from "./ChatMarkdown";
import * as clipboard from "./chat/clipboard";
import { setPanelLinkHandler } from "./chat/panelLinks";

afterEach(() => {
  cleanup();
  setPanelLinkHandler(null);
  vi.restoreAllMocks();
});

const url = "https://example.com/pr?view=all#diff";
const links = [`[PR](${url})`, `\`${url}\``];

it.each(links)("预览出现后单击链接一次就打开 %s", async (text) => {
  const panel = vi.fn();
  const external = vi.spyOn(api, "openLink").mockResolvedValue(undefined);
  setPanelLinkHandler(panel);
  render(<ChatMarkdown text={text} />);
  const link = screen.getByRole("link");
  fireEvent.mouseEnter(link);
  await screen.findByRole("button", { name: "在系统浏览器打开" });
  // 只派发 click 会漏掉按下时预览卡把这次点击拦掉的情况。
  fireEvent.pointerDown(link);
  fireEvent.pointerUp(link);
  fireEvent.click(link);
  expect(panel).toHaveBeenCalledWith(url);
  expect(external).not.toHaveBeenCalled();
  fireEvent.mouseEnter(link);
  const button = await screen.findByRole("button", { name: "在系统浏览器打开" });
  fireEvent.mouseLeave(link);
  fireEvent.mouseEnter(button);
  fireEvent.click(button);
  expect(external).toHaveBeenCalledWith(url);
  expect(panel).toHaveBeenCalledTimes(1);
  expect(screen.queryByRole("button", { name: "在系统浏览器打开" })).toBeNull();
});

it.each(links)("右键菜单复制完整网址，按所选方式打开 %s", async (text) => {
  const panel = vi.fn();
  const external = vi.spyOn(api, "openLink").mockResolvedValue(undefined);
  const copy = vi.spyOn(clipboard, "copyPlainText").mockResolvedValue(true);
  setPanelLinkHandler(panel);
  render(<ChatMarkdown text={text} />);
  const link = screen.getByRole("link");
  fireEvent.mouseEnter(link);
  await screen.findByRole("button", { name: "在系统浏览器打开" });
  expect(fireEvent.contextMenu(link)).toBe(false);
  expect(screen.queryByRole("button", { name: "在系统浏览器打开" })).toBeNull();
  expect(link.querySelector('[data-link-kind="web"] svg[aria-hidden="true"]')).toBeTruthy();
  fireEvent.click(screen.getByRole("menuitem", { name: "复制链接地址" }));
  expect(copy).toHaveBeenCalledWith(url);
  expect(screen.queryByRole("menu")).toBeNull();
  expect(panel).not.toHaveBeenCalled();
  expect(external).not.toHaveBeenCalled();

  fireEvent.contextMenu(link);
  fireEvent.click(screen.getByRole("menuitem", { name: "在 Meowo 打开" }));
  expect(panel).toHaveBeenCalledWith(url);
  expect(external).not.toHaveBeenCalled();
  fireEvent.contextMenu(link);
  fireEvent.click(screen.getByRole("menuitem", { name: "在系统浏览器打开" }));
  expect(external).toHaveBeenCalledWith(url);
  expect(panel).toHaveBeenCalledTimes(1);
  expect(screen.queryByRole("menu")).toBeNull();
});
