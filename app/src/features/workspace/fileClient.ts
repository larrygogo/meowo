import {
  listDirEntries,
  readFileText,
  readImagePreview,
  searchProjectFiles,
} from "../../api";

/**
 * Workspace 文件能力的客户端边界。功能组件只依赖这组类型化方法，
 * Tauri 与 Remote 仍由 api.ts 共用同一命令契约，后续独立移动端可在这一层替换传输。
 */
export interface WorkspaceFileClient {
  list: typeof listDirEntries;
  readText: typeof readFileText;
  readImage: typeof readImagePreview;
  search: typeof searchProjectFiles;
}

export const workspaceFileClient: WorkspaceFileClient = {
  list: listDirEntries,
  readText: readFileText,
  readImage: readImagePreview,
  search: searchProjectFiles,
};
