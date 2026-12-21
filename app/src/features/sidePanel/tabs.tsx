import type { MutableRefObject, ReactNode } from "react";
import type { RepoChangesDto } from "../../api";
import { LazyFilesView } from "../../views/chat/lazyDiff";
import { PathMentionContext } from "../../views/chat/pathMenu";
import { PanelPromptContext } from "../../views/chat/panelPrompt";
import { SourceControl, type ScmReveal } from "../../views/chat/SourceControl";
import { useWorkspaceFileRoots, WorkspaceFileRootPicker, type FileRootItem } from "../workspace/fileRoots";
import type { SessionPanelModel } from "./model";

/**
 * 桌面侧栏与手机面板共用的页签内容。外壳只管页签栏、布局与 Esc；「文件」「更改」长什么样、
 * 读哪个目录、怎么切仓库都在这里，两端不再各写一份。
 */

/** 「文件」浏览哪个目录、顶上列哪些可切换的目录（虚拟工作区挂载目录 + 相关仓库 / worktree）。 */
export function useSessionFileRoots(model: Pick<SessionPanelModel, "cwd" | "selectedRoot" | "repos">): { root: string; roots: FileRootItem[] } {
  const extra = (model.repos ?? []).map((repo) => ({ path: repo.root, name: repo.name, isCwdRepo: repo.isCwdRepo }));
  return useWorkspaceFileRoots(model.cwd, model.selectedRoot, extra);
}

/** 面板里的路径菜单「添加到对话」、失败提示「交给 agent」：模型没给（手机）就是 null，菜单不出这两项。 */
export function SessionPanelProviders({ model, children }: { model: SessionPanelModel; children: ReactNode }) {
  return (
    <PathMentionContext.Provider value={model.onMention}>
      <PanelPromptContext.Provider value={model.onInsertPrompt}>
        {children}
      </PanelPromptContext.Provider>
    </PathMentionContext.Provider>
  );
}

export function FilesTab({ model, files, live, reveal = null, onRevealed }: {
  model: SessionPanelModel;
  /** useSessionFileRoots 的结果：外壳要用同一个 root 判断定位请求，所以由外壳算好传进来。 */
  files: { root: string; roots: readonly FileRootItem[] };
  live: boolean;
  reveal?: { rel: string; nonce: number; line?: number | null } | null;
  onRevealed?: (nonce: number) => void;
}) {
  const rootPicker = files.roots.length > 1 ? (
    <WorkspaceFileRootPicker root={files.root} roots={files.roots} onSelect={model.onSelectRoot} />
  ) : null;
  // 切目录重挂，避免树展开态和选中文件跨目录串场。
  return (
    <LazyFilesView
      key={files.root}
      onChanged={model.onChanged}
      cwd={files.root}
      rootPicker={rootPicker}
      sessionCwd={model.cwd}
      live={live}
      reveal={reveal}
      onRevealed={onRevealed}
    />
  );
}

export function ChangesTab({ model, repos, escOverrideRef, visible, live, reveal, onRevealed }: {
  model: SessionPanelModel;
  /** changeReposOf 的结果（非空才渲染这个页签）。 */
  repos: readonly RepoChangesDto[];
  escOverrideRef: MutableRefObject<(() => void) | null>;
  visible: boolean;
  /** 面板可见时在后台查打开的 diff 过期没有；不给 = 不查（手机面板沿用原行为）。 */
  live?: boolean;
  reveal?: ScmReveal | null;
  onRevealed?: (nonce: number) => void;
}) {
  return (
    <SourceControl
      key={model.cwd}
      cwd={model.cwd}
      repos={repos}
      selectedRoot={model.selectedRoot}
      onSelectRoot={model.onSelectRoot}
      onChanged={model.onChanged}
      comments={model.comments}
      touchedPaths={model.touchedPaths}
      turnTouchedPaths={model.turnTouchedPaths}
      onAddComment={model.onAddComment}
      onRemoveComment={model.onRemoveComment}
      escOverrideRef={escOverrideRef}
      live={live}
      sessionId={model.sessionId}
      visible={visible}
      reveal={reveal}
      onRevealed={onRevealed}
    />
  );
}
