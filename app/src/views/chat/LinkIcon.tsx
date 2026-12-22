import { Icon } from "../../icons/Icon";
import { icGlobe } from "../../icons/glyphs";
import { icFile, icFileZip, icImage } from "../../icons/glyphs.chat";
import { previewKindOf } from "./filePreview";

const glyphs = { web: icGlobe, file: icFile, image: icImage, archive: icFileZip };

/** 只看目标，不按作者起的标题猜类型。网址即使以图片后缀结尾也走网页入口。 */
export function LinkIcon({ path }: { path?: string }) {
  const kind = !path ? "web" : previewKindOf(path) === "image" ? "image"
    : /\.(?:zip|7z|rar|tar|tgz|gz|xz|bz2|zst)$/i.test(path) ? "archive" : "file";
  return <span className="chat-link-icon" data-link-kind={kind} aria-hidden="true"><Icon glyph={glyphs[kind]} size={14} /></span>;
}
