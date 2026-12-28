import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import { DirectGate } from "./DirectGate";

const connection = vi.hoisted(() => ({
  state: "connecting",
  restored: false,
}));

vi.mock("./client", () => ({
  directStatus: () => connection.state,
  restoringDirect: () => connection.restored,
  subscribeDirect: () => () => {},
  directFailure: () => "directFailed",
  directSteps: () => "",
  directDiagnostic: () => undefined,
  connectDirect: vi.fn(),
  pairDirect: vi.fn(),
  forgetDirect: vi.fn(),
}));

beforeEach(() => {
  connection.state = "connecting";
  connection.restored = false;
});
afterEach(cleanup);

it("首次扫码等配对成功再打开会话", () => {
  render(<DirectGate><span>会话内容</span></DirectGate>);
  expect(screen.queryByText("会话内容")).toBeNull();
  expect(document.querySelector(".direct-gate")).toBeTruthy();
});

it("已配对的手机刷新时先恢复界面，通道打开后原地恢复操作", () => {
  connection.restored = true;
  const app = <DirectGate><input aria-label="草稿" /></DirectGate>;
  const { rerender } = render(app);
  expect(document.querySelector(".direct-gate")).toBeNull();
  const input = screen.getByLabelText("草稿");
  expect(input.closest("[inert]")).toBeNull();
  connection.state = "connected";
  rerender(<DirectGate><input aria-label="草稿" /></DirectGate>);
  expect(screen.getByLabelText("草稿")).toBe(input);
  expect(input.closest("[inert]")).toBeNull();
  connection.state = "connecting";
  rerender(<DirectGate><input aria-label="草稿" /></DirectGate>);
  expect(document.querySelector(".direct-gate")).toBeNull();
  expect(screen.getByLabelText("草稿")).toBe(input);
  connection.state = "failed";
  rerender(<DirectGate><input aria-label="草稿" /></DirectGate>);
  expect(screen.getByRole("alert")).toBeTruthy();
  expect(input.closest("[inert]")).toBeNull();
  expect(document.querySelector(".direct-gate")).toBeNull();
});
