import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import * as api from "../api";
import { ChatMarkdown } from "./ChatMarkdown";
import { setPanelLinkHandler } from "./chat/panelLinks";

afterEach(() => {
  cleanup();
  setPanelLinkHandler(null);
  vi.restoreAllMocks();
});

it.each(["[PR](https://example.com/pr)", "`https://example.com/pr`"])("选择链接打开方式 %s", async (text) => {
  const panel = vi.fn();
  const external = vi.spyOn(api, "openLink").mockResolvedValue(undefined);
  setPanelLinkHandler(panel);
  render(<ChatMarkdown text={text} />);
  const link = screen.getByRole("link");
  fireEvent.click(link);
  expect(panel).toHaveBeenCalledWith("https://example.com/pr");
  expect(external).not.toHaveBeenCalled();
  fireEvent.mouseEnter(link);
  const button = await screen.findByRole("button", { name: "在系统浏览器打开" });
  fireEvent.mouseLeave(link);
  fireEvent.mouseEnter(button);
  fireEvent.click(button);
  expect(external).toHaveBeenCalledWith("https://example.com/pr");
  expect(panel).toHaveBeenCalledTimes(1);
  expect(screen.queryByRole("button", { name: "在系统浏览器打开" })).toBeNull();
});
