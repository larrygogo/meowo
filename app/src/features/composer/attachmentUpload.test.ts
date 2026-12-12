import { describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({ savePastedAttachment: vi.fn() }));
vi.mock("../../api", async (orig) => ({ ...(await orig<typeof import("../../api")>()), ...api }));

import { ATTACHMENT_LIMIT, mergeAttachments, uploadFiles } from "./attachmentUpload";
import { attachmentOf } from "../../views/chat/drafts";

describe("mergeAttachments", () => {
  it("按路径去重，截到上限，截掉了就报 overflow", () => {
    const current = [attachmentOf("C:/a.png")];
    const same = mergeAttachments(current, [attachmentOf("C:/a.png")]);
    expect(same.next).toHaveLength(1);
    expect(same.overflow).toBe(false);

    const many = Array.from({ length: ATTACHMENT_LIMIT + 2 }, (_, index) => attachmentOf(`C:/${index}.png`));
    const capped = mergeAttachments(current, many);
    expect(capped.next).toHaveLength(ATTACHMENT_LIMIT);
    expect(capped.overflow).toBe(true);
  });
});

describe("uploadFiles", () => {
  it("超过上限的不上传，并报 overLimit；落盘失败的原因带回来", async () => {
    api.savePastedAttachment.mockReset();
    api.savePastedAttachment.mockImplementation((name: string) =>
      name === "bad.png" ? Promise.reject(new Error("disk full")) : Promise.resolve(`C:/tmp/${name}`));
    const files = Array.from({ length: ATTACHMENT_LIMIT + 1 }, (_, index) => new File([new Uint8Array([1])], index === 0 ? "bad.png" : `${index}.png`));
    const { fresh, failed, overLimit } = await uploadFiles(files);
    expect(api.savePastedAttachment).toHaveBeenCalledTimes(ATTACHMENT_LIMIT);
    expect(fresh).toHaveLength(ATTACHMENT_LIMIT - 1);
    expect(failed).toBeInstanceOf(Error);
    expect(overLimit).toBe(true);
  });
});
