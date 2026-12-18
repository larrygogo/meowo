import { Dropdown } from "../../views/menu";
import { folderName } from "../../paths";
import { useT } from "../../i18n";
import { useWorkspaces, workspaceOf } from "../../workspaces";

export type ExtraFileRoot = { path: string; name: string; isCwdRepo: boolean };
export type FileRootItem = { path: string; label: string };

export const sameFileRoot = (a: string, b: string) =>
  a.replace(/\\/g, "/").replace(/\/+$/, "").toLowerCase()
  === b.replace(/\\/g, "/").replace(/\/+$/, "").toLowerCase();

/** 文件浏览的目录模型不依赖 Git DTO；额外仓库只作为可切换目录输入。 */
export function workspaceFileRootModel(
  cwd: string,
  selectedRoot: string | null,
  workspaceDirs: readonly { path: string; exists: boolean }[],
  extraRoots: readonly ExtraFileRoot[],
): { root: string; roots: FileRootItem[] } {
  const dirs = workspaceDirs.filter((dir) => dir.exists).map((dir) => dir.path);
  const workdirPicked = !selectedRoot || sameFileRoot(selectedRoot, cwd);
  const pickedDir = selectedRoot ? dirs.find((dir) => sameFileRoot(dir, selectedRoot)) ?? null : null;
  const pickedExtra = !workdirPicked && selectedRoot
    ? extraRoots.find((repo) => sameFileRoot(repo.path, selectedRoot)) ?? null
    : null;
  const root = pickedDir
    ?? (pickedExtra && !pickedExtra.isCwdRepo
      ? pickedExtra.path
      : dirs.length > 0 && workdirPicked ? dirs[0] : cwd);

  if (dirs.length > 0) {
    const roots = dirs.map((path) => ({ path, label: folderName(path) }));
    const extras = extraRoots
      .filter((repo) => !dirs.some((dir) => sameFileRoot(dir, repo.path)))
      .map((repo) => ({ path: repo.path, label: repo.name }));
    return { root, roots: [...roots, ...extras] };
  }

  const others = extraRoots.filter((repo) => !repo.isCwdRepo);
  if (others.length === 0) return { root, roots: [] };
  return {
    root,
    roots: [{ path: cwd, label: "" }, ...others.map((repo) => ({ path: repo.path, label: repo.name }))],
  };
}

export function useWorkspaceFileRoots(
  cwd: string,
  selectedRoot: string | null,
  extraRoots: readonly ExtraFileRoot[],
) {
  useWorkspaces();
  return workspaceFileRootModel(cwd, selectedRoot, workspaceOf(cwd)?.dirs ?? [], extraRoots);
}

export function WorkspaceFileRootPicker({ root, roots, onSelect }: {
  root: string;
  roots: readonly FileRootItem[];
  onSelect: (root: string) => void;
}) {
  const t = useT();
  const current = roots.find(item => sameFileRoot(item.path, root));
  return (
    <div className="files-roots" data-tip={root}>
      <Dropdown
        align="left"
        label={t.chat.filesRepoSwitch + " · " + (current?.label || folderName(root))}
        value={current?.path ?? root}
        options={roots.map(item => ({
          value: item.path,
          label: item.label || folderName(item.path),
          sub: item.label ? item.path : t.chat.filesWorkdir + " · " + item.path,
        }))}
        onChange={onSelect}
      />
    </div>
  );
}
