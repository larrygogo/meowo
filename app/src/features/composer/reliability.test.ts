import { expect, it, vi } from "vitest";
import { loadStoredDrafts, saveStoredDraft } from "../../views/chat/drafts";
import { uploadFiles } from "./attachmentUpload";

it("坏草稿不影响其他会话", () => {
  localStorage.setItem("meowo-chat-draft:5", "{");
  saveStoredDraft(6, "ok", []);
  expect(loadStoredDrafts().get(6)?.prompt).toBe("ok");
});

it("超大附件在读取前拒绝", async () => {
  const file = new File([], "large.bin");
  Object.defineProperty(file, "size", { value: 2 ** 30 });
  file.arrayBuffer = vi.fn().mockRejectedValue(new Error());
  await uploadFiles([file]);
  expect(file.arrayBuffer).not.toHaveBeenCalled();
});
