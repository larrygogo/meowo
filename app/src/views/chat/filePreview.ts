/** 路径的小写扩展名。对话里也有 Windows 原生路径，点文件和目录名里的点不算扩展名。 */
export function extKeyOf(path: string): string {
  const base = path.slice(Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\")) + 1);
  const dot = base.lastIndexOf(".");
  return dot > 0 ? base.slice(dot + 1).toLowerCase() : "";
}

// 与后端 image_mime 保持一致。对话入口和文件页共用，首屏不引入改动面板。
const IMAGE_EXTS = new Set(["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "svg", "avif"]);

export function previewKindOf(path: string): "image" | "markdown" | null {
  const ext = extKeyOf(path);
  if (IMAGE_EXTS.has(ext)) return "image";
  if (ext === "md" || ext === "markdown") return "markdown";
  return null;
}

/** SVG 可以定位到源码行，位图上附带的行号没有这个含义。 */
export function previewAsImage(path: string, line: number | null): boolean {
  return previewKindOf(path) === "image" && !(line && extKeyOf(path) === "svg");
}
