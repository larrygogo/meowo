import { createContext, useContext, useState, type Dispatch, type ReactNode, type SetStateAction } from "react";
import type { Attachment } from "../../views/chat/drafts";

type Editor = {
  /** 每次输入都是新的一份，发出后改成相同文字也认得出来。 */
  draft?: { body: string; attachments?: Attachment[] };
  request?: { key: string; id: string; dispatchId: string; error?: string };
};

type Editors = Map<string, Editor>;
const Context = createContext<[Editors, Dispatch<SetStateAction<Editors>>] | null>(null);

// 换任务、收起面板、打开设置都会卸载操作区。草稿和在途请求按任务留在这个窗口，
// 单独更新用到它们的操作区，不写入普通会话的草稿，也不让整段对话随输入重绘。
export function DelegationEditors({ children }: { children: ReactNode }) {
  const editors = useState<Editors>(() => new Map());
  return <Context.Provider value={editors}>{children}</Context.Provider>;
}

export function useTaskEditor(taskId: string) {
  const context = useContext(Context);
  if (!context) throw new Error("Missing DelegationEditors");
  const [editors, setEditors] = context;
  const update = (change: (editor: Editor) => Editor) => setEditors((previous) => {
    const editor = change(previous.get(taskId) ?? {});
    const next = new Map(previous);
    if (editor.draft || editor.request) next.set(taskId, editor);
    else next.delete(taskId);
    return next;
  });
  return [editors.get(taskId) ?? {}, update] as const;
}
