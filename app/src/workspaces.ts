/**
 * 虚拟工作区名册（任务 20261205-virtual-workspace）：Meowo 里起的名字 + 若干实体目录，会话 cwd 是它的
 * 中枢目录（`~/.meowo/workspaces/<slug>-<id>`）。侧栏、新建页、组头都拿中枢目录当工作区的键（与文件夹
 * 工作区同一套按路径的机制），只在显示时换成名字——名字从这里查。
 *
 * 全窗口一份：桌面收 `workspaces-changed` 事件刷新；手机收不到 Tauri 事件，拉侧栏工作区清单时顺带重拉。
 */
import { useSyncExternalStore } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { WorkspaceDto } from "./generated/contracts/WorkspaceDto";
import type { WorkspaceCreateArgs } from "./generated/contracts/bridge/WorkspaceCreateArgs";
import type { WorkspaceUpdateArgs } from "./generated/contracts/bridge/WorkspaceUpdateArgs";
import { pathKey, registerFolderNameOverride } from "./paths";

export type Workspace = WorkspaceDto;

let list: readonly Workspace[] = [];
let byKey = new Map<string, Workspace>();
const listeners = new Set<() => void>();
let started = false;
let inflight: Promise<void> | null = null;

function set(next: readonly Workspace[]) {
  list = next;
  byKey = new Map(next.map((ws) => [pathKey(ws.hub), ws]));
  for (const fn of listeners) fn();
}

/** 重拉名册。并发调用合并成一次。 */
export function refreshWorkspaces(): Promise<void> {
  if (inflight) return inflight;
  inflight = invoke<Workspace[]>("workspace_list")
    .then((next) => { if (Array.isArray(next)) set(next); })
    .catch(() => {})
    .finally(() => { inflight = null; });
  return inflight;
}

function start() {
  if (started) return;
  started = true;
  void refreshWorkspaces();
  listen("workspaces-changed", () => void refreshWorkspaces()).catch(() => {});
}

function subscribe(fn: () => void) {
  start();
  listeners.add(fn);
  return () => { listeners.delete(fn); };
}

registerFolderNameOverride((cwd) => workspaceOf(cwd)?.name ?? null);

/** 全部虚拟工作区（新建的在前）。 */
export function useWorkspaces(): readonly Workspace[] {
  return useSyncExternalStore(subscribe, () => list, () => list);
}

/** cwd 是虚拟工作区的中枢目录时返回它（不订阅；组件里配合 useWorkspaces 用）。 */
export function workspaceOf(cwd: string | null | undefined): Workspace | null {
  if (!cwd) return null;
  return byKey.get(pathKey(cwd)) ?? null;
}

/** 测试用：直接灌名册。 */
export function __setWorkspacesForTest(next: readonly Workspace[]) {
  started = true;
  set(next);
}

export function createWorkspace(name: string, dirs: string[]): Promise<Workspace> {
  return invoke<Workspace>("workspace_create", { name, dirs } satisfies WorkspaceCreateArgs).then((ws) => {
    // 立即乐观并入本地名册，避免新建会话页在异步 refreshWorkspaces 完成前短暂露出中枢目录 slug。
    set([ws, ...list.filter((item) => pathKey(item.hub) !== pathKey(ws.hub))]);
    void refreshWorkspaces();
    return ws;
  });
}

export function updateWorkspace(hub: string, name: string, dirs: string[]): Promise<Workspace> {
  return invoke<Workspace>("workspace_update", { hub, name, dirs } satisfies WorkspaceUpdateArgs).then((ws) => { void refreshWorkspaces(); return ws; });
}

// ═══ 编辑弹窗的打开通道：侧栏、新建页、组头菜单都能叫出同一个弹窗，由窗口里唯一的 WorkspaceEditorHost 渲染。

export type EditorRequest = { hub: string | null; onSaved?: (ws: Workspace) => void };
let editor: EditorRequest | null = null;
const editorListeners = new Set<() => void>();

/** 打开新建（hub = null）或编辑工作区的弹窗。 */
export function openWorkspaceEditor(req: EditorRequest) {
  editor = req;
  for (const fn of editorListeners) fn();
}

export function closeWorkspaceEditor() {
  editor = null;
  for (const fn of editorListeners) fn();
}

export function useWorkspaceEditor(): EditorRequest | null {
  return useSyncExternalStore(
    (fn) => { editorListeners.add(fn); return () => { editorListeners.delete(fn); }; },
    () => editor,
    () => editor,
  );
}
