import { expect, it } from "vitest";
import { splitUserText } from "./Message";
import { attachmentOf } from "./drafts";

it("图片引用保留路径内的方括号和正文", () => {
  const parsed = splitUserText("说明\n[Image: source: C:/[项目]/图[1] 副本.png]\n[Image: source: /tmp/b.png]");
  expect(parsed.images.map(image => image.path)).toEqual(["C:/[项目]/图[1] 副本.png", "/tmp/b.png"]);
  expect(parsed.body).toBe("说明");
});

it("正文里的解析代码不会被当成图片附件", () => {
  const text = `let path = text.split("[Image: source: ").nth(1).and_then((rest) => rest.strip_suffix(']'));`;
  const parsed = splitUserText(text);
  expect(parsed.images).toEqual([]);
  expect(parsed.body).toBe(text);
});

it("草稿和历史记录都识别 AVIF", () => {
  expect(attachmentOf("C:/a.AVIF").image).toBe(true);
  expect(splitUserText("说明\nC:/a.AVIF").images).toHaveLength(1);
});
