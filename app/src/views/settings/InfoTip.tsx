// 标签旁的 ⓘ：补充信息放进悬停提示（全局 TooltipLayer 读 data-tip），不占一行常驻灰字。
// 照账号页「用量轮询」那颗 .acct-info 抽出来共用。可访问名称就是提示原文，读屏不用悬停也能听到。
// 只放「不看也不会做错决定」的补充；会影响数据、档位区别这类要常驻在行里（docs/copy-style.md「先问该不该存在」）。
// 单独一个文件：glyphs.settings 是分档注册表，widgets 会被入口间接引用，不能把它拖进上游 chunk（icons.test）。
import { Icon } from "../../icons/Icon";
import { icInfo } from "../../icons/glyphs.settings";

export function InfoTip({ tip }: { tip: string }) {
  return (
    <button type="button" className="acct-info info-tip" aria-label={tip} data-tip={tip}>
      <Icon glyph={icInfo} size={14} />
    </button>
  );
}

/**
 * 不显示、只供设置搜索的关键词（和 proxy.searchExtra 同一做法）。说明删掉或挪走后，
 * 用户惯用的搜法（「字号」「行距」、text size）仍要能命中这一行。只放会被搜的词，不放整句说明。
 * aria-hidden：读屏已经有行标题，不再念一串关键词。
 */
export function SearchHint({ text }: { text: string }) {
  return <span className="chat-sronly" aria-hidden="true">{text}</span>;
}
