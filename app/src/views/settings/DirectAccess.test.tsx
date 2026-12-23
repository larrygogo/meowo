import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({
  directRelayStatus: vi.fn(),
  copyDirectRelay: vi.fn(),
  setDirectRelay: vi.fn(),
  setDirectRelayEnabled: vi.fn(),
}));
vi.mock("../../api", async (original) => ({ ...(await original<typeof import("../../api")>()), ...api }));

import { RelayAccess } from "./DirectAccess";
import { zh } from "../../i18n/zh";

const ADDRESS = "124.220.33.132:3478";

afterEach(cleanup);

describe("RelayAccess", () => {
  beforeEach(() => {
    Object.values(api).forEach((mock) => mock.mockReset());
    api.copyDirectRelay.mockResolvedValue(undefined);
    api.setDirectRelay.mockResolvedValue(undefined);
    api.setDirectRelayEnabled.mockResolvedValue(undefined);
  });

  it("关闭中转时保留地址，重新开启时只切换状态", async () => {
    api.directRelayStatus
      .mockResolvedValueOnce({ address: ADDRESS, enabled: true })
      .mockResolvedValueOnce({ address: ADDRESS, enabled: false })
      .mockResolvedValueOnce({ address: ADDRESS, enabled: true });
    render(<RelayAccess />);

    const toggle = await screen.findByRole("switch", { name: zh.remote.relayTitle });
    expect(screen.getByText(zh.remote.relayOn(ADDRESS))).toBeTruthy();
    fireEvent.click(toggle);
    await waitFor(() => expect(api.setDirectRelayEnabled).toHaveBeenCalledWith(false));
    expect(await screen.findByText(zh.remote.relayOff(ADDRESS))).toBeTruthy();
    expect(screen.getByRole("switch", { name: zh.remote.relayTitle }).getAttribute("aria-checked")).toBe("false");

    fireEvent.click(screen.getByRole("switch", { name: zh.remote.relayTitle }));
    await waitFor(() => expect(api.setDirectRelayEnabled).toHaveBeenCalledWith(true));
    expect(await screen.findByText(zh.remote.relayOn(ADDRESS))).toBeTruthy();
  });

  it("保存新连接串后自动启用中转", async () => {
    api.directRelayStatus
      .mockResolvedValueOnce({ address: null, enabled: false })
      .mockResolvedValueOnce({ address: ADDRESS, enabled: true });
    render(<RelayAccess />);
    const input = await screen.findByLabelText(zh.remote.relayTitle);
    fireEvent.change(input, { target: { value: "turn://0123456789abcdef@" + ADDRESS } });
    fireEvent.click(screen.getByRole("button", { name: zh.remote.relaySave }));
    await waitFor(() => expect(api.setDirectRelay).toHaveBeenCalledWith("turn://0123456789abcdef@" + ADDRESS));
    expect(await screen.findByText(zh.remote.relayOn(ADDRESS))).toBeTruthy();
  });

  it("复制分享链接时只调用后端剪贴板命令", async () => {
    api.directRelayStatus.mockResolvedValue({ address: ADDRESS, enabled: false });
    render(<RelayAccess />);
    fireEvent.click(await screen.findByRole("button", { name: zh.remote.relayCopy }));
    await waitFor(() => expect(api.copyDirectRelay).toHaveBeenCalledTimes(1));
    expect(await screen.findByRole("button", { name: zh.remote.relayCopied })).toBeTruthy();
  });
});
