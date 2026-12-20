import { createContext, useContext, useState, type Dispatch, type ReactNode, type SetStateAction } from "react";

type Editor = {
  draft?: { taskId: string; body: string };
  request?: { key: string; id: string; dispatchId?: string; error?: string };
};

type Editors = Map<number, Editor>;
const Context = createContext<[Editors, Dispatch<SetStateAction<Editors>>] | null>(null);

// 看子会话、打开设置都会卸载主会话的委派区。草稿和在途请求只留在这个窗口，
// 单独更新用到它们的委派区，不写入普通会话的草稿，也不让整段对话随输入重绘。
export function DelegationEditors({ children }: { children: ReactNode }) {
  const editors = useState<Editors>(() => new Map());
  return <Context.Provider value={editors}>{children}</Context.Provider>;
}

export function useDelegationEditor(sessionId: number) {
  const context = useContext(Context);
  if (!context) throw new Error("Missing DelegationEditors");
  const [editors, setEditors] = context;
  const update = (change: (editor: Editor) => Editor) => setEditors((previous) => {
    const editor = change(previous.get(sessionId) ?? {});
    const next = new Map(previous);
    if (editor.draft || editor.request) next.set(sessionId, editor);
    else next.delete(sessionId);
    return next;
  });
  return [editors.get(sessionId) ?? {}, update] as const;
}
