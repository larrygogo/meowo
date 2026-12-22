import { Dropdown } from "../../views/menu";
import { folderName } from "../../paths";
import { useT } from "../../i18n";

export type ExtraFileRoot = { path: string; name: string; isCwdRepo: boolean };
export type FileRootItem = { path: string; label: string };
export type FileRoots = { root: string; roots: readonly FileRootItem[] };

export const sameFileRoot = (a: string, b: string) =>
  a.replace(/\\/g, "/").replace(/\/+$/, "").toLowerCase()
  === b.replace(/\\/g, "/").replace(/\/+$/, "").toLowerCase();

/** 文件浏览的目录模型不依赖 Git DTO；额外仓库只作为可切换目录输入。 */
export function workspaceFileRootModel(
  cwd: string,
  selectedRoot: string | null,
  workspaceDirs: readonly { path: string; exists: boolean }[],
  extraRoots: readonly ExtraFileRoot[],
): FileRoots {
  const dirs = workspaceDirs.filter((dir) => dir.exists).map(({ path }) => ({ path, label: folderName(path) }));
  const extras = extraRoots
    .filter((repo) => !repo.isCwdRepo && !sameFileRoot(repo.path, cwd) && !dirs.some((dir) => sameFileRoot(dir.path, repo.path)))
    .map((repo) => ({ path: repo.path, label: repo.name }));
  if (!dirs.length && !extras.length) return { root: cwd, roots: [] };

  // 默认只列项目。对话链接指向会话目录里的交付物时临时列出该目录，仍可切回任一项目。
  const roots = [...(dirs.length ? dirs : [{ path: cwd, label: "" }]), ...extras];
  if (dirs.length && selectedRoot && sameFileRoot(selectedRoot, cwd) && !roots.some((dir) => sameFileRoot(dir.path, cwd))) {
    roots.push({ path: cwd, label: "" });
  }
  const selected = selectedRoot && roots.find((item) => sameFileRoot(item.path, selectedRoot));
  return { root: (selected || roots[0]).path, roots };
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
