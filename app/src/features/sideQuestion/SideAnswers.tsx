import type { RefObject } from "react";
import type { SideQuestion } from "../../generated/contracts/SideQuestion";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icClose } from "../../icons/glyphs";
import { remoteUi } from "../../remoteMode";
import { focusAfterRemoval } from "../../views/chat/focusAfterRemoval";
import type { SideAnswer } from "./useSideQuestions";

/**
 * composer 上方的侧问卡（问题、答案或「正在回答 / 没读到」、关闭、再问一次）。没有卡时不渲染。
 * DOM 与 className 原样搬自 ChatWindow。
 */
export function SideAnswers({ answers, spec, onRemove, onRetry, promptInputRef }: {
  answers: SideAnswer[];
  /** 插件声明的侧问通道；没有就不给「再问一次」。 */
  spec: SideQuestion | null | undefined;
  onRemove: (id: number) => void;
  /** 再问一次：把 `<command> <问题>` 原样重发。 */
  onRetry: (text: string) => void;
  promptInputRef: RefObject<HTMLTextAreaElement>;
}) {
  const t = useT();
  if (answers.length === 0) return null;
  return (
    <div className="chat-side-answers">
      {answers.map((entry) => (
        <section key={entry.id} className="chat-side-answer" aria-label={t.chat.sideQuestionTag}>
          <div className="chat-side-answer-head">
            <span className="chat-side-answer-tag" data-tip={t.chat.sideQuestionTip}>{t.chat.sideQuestionTag}</span>
            <span className="chat-side-answer-q">{entry.question}</span>
            <button
              type="button"
              className="chat-side-answer-close"
              aria-label={t.chat.sideQuestionClose}
              onClick={(event) => {
                // 卡片随之卸载：焦点交给下一张侧问卡的关闭钮，没有了回输入框（同附件「×」，走查 C-10 同类）。
                focusAfterRemoval(event.currentTarget, { list: ".chat-side-answers", item: ".chat-side-answer-close", fallback: () => promptInputRef.current });
                onRemove(entry.id);
              }}
            >
              <Icon glyph={icClose} size={12} />
            </button>
          </div>
          <div className={"chat-side-answer-body" + (entry.answer === null || entry.failed ? " is-muted" : "")} role="status">
            {entry.answer === null ? t.chat.sideQuestionAnswering : entry.failed ? t.chat.sideQuestionFailed : entry.answer}
          </div>
          {/* 没读到：答案只活在 CLI 的覆盖层里，覆盖层已经关了（读取到点会收掉它），终端上也
              找不回来——此前「请到终端查看」是一句空话。给「再问一次」：原样重发同一个侧问。 */}
          {entry.failed && spec && (
            <button
              type="button"
              className="chat-send-takeover"
              onClick={() => {
                const command = spec?.command;
                if (!command) return;
                if (!remoteUi()) promptInputRef.current?.focus();
                onRemove(entry.id);
                onRetry(`${command} ${entry.question}`);
              }}
            >{t.chat.sideQuestionRetry}</button>
          )}
        </section>
      ))}
    </div>
  );
}
