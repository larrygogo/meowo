import type { ComposerCompletion } from "./useComposerCompletion";

/** `@` 文件补全菜单:复用斜杠菜单的外观;候选是项目内名称命中的文件(相对路径)。
 *  桌面与手机同一形态（手机的斜杠面板是因为命令表长、要搜索；@ 候选最多 8 条，下拉够用）。
 *  键盘交互在输入框的 onKeyDown（useComposerCompletion.completionKeyDown）。 */
export function AtMenu({ completion }: { completion: Pick<ComposerCompletion, "at"> }) {
  const { atQuery, atFiles, atActive, setAtIndex, pickAtFile } = completion.at;
  if (!(atFiles.length > 0 && atQuery !== null)) return null;
  return <div className="dd-menu chat-slash-menu" role="listbox" id="chat-at-listbox">
    {atFiles.map((rel, index) => (
      <button type="button" key={rel} role="option" id={`chat-at-option-${index}`} aria-selected={index === atActive} className="chat-slash-item"
        style={index === atActive ? { background: "var(--fill-selected)" } : undefined}
        onMouseEnter={() => setAtIndex(index)}
        onClick={() => pickAtFile(rel)}>
        <code>@{rel}</code>
      </button>
    ))}
  </div>;
}
