/**
 * bot 名册（任务 20261209-meowo-bots 第一期）：Meowo 里起的名字 + 人设 + Meowo 自己管的记忆。
 * bot 的长期会话 cwd 是它的家目录（`~/.meowo/bots/<id>`），侧栏按这个目录认出 bot 的会话——名字从这里查。
 *
 * 全窗口一份：桌面收 `bots-changed` 事件刷新。手机第一期不接。
 */
import { useSyncExternalStore } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { BotDto } from "./generated/contracts/BotDto";
import type { BotDetailDto } from "./generated/contracts/BotDetailDto";
import { pathKey, registerFolderNameOverride } from "./paths";

export type Bot = BotDto;
export type BotDetail = BotDetailDto;

let list: readonly Bot[] = [];
let byKey = new Map<string, Bot>();
const listeners = new Set<() => void>();
let started = false;
let inflight: Promise<void> | null = null;

function set(next: readonly Bot[]) {
  list = next;
  byKey = new Map(next.map((b) => [pathKey(b.home), b]));
  for (const fn of listeners) fn();
}

/** 重拉名册。并发调用合并成一次。 */
export function refreshBots(): Promise<void> {
  if (inflight) return inflight;
  inflight = invoke<Bot[]>("bot_list")
    .then((next) => { if (Array.isArray(next)) set(next); })
    .catch(() => {})
    .finally(() => { inflight = null; });
  return inflight;
}

function start() {
  if (started) return;
  started = true;
  void refreshBots();
  listen("bots-changed", () => void refreshBots()).catch(() => {});
}

function subscribe(fn: () => void) {
  start();
  listeners.add(fn);
  return () => { listeners.delete(fn); };
}

registerFolderNameOverride((cwd) => botOf(cwd)?.name ?? null);

/** 全部 bot（先建的在前）。 */
export function useBots(): readonly Bot[] {
  return useSyncExternalStore(subscribe, () => list, () => list);
}

/** cwd 是 bot 家目录时返回它（不订阅；组件里配合 useBots 用）。 */
export function botOf(cwd: string | null | undefined): Bot | null {
  if (!cwd) return null;
  return byKey.get(pathKey(cwd)) ?? null;
}

/** 测试用：直接灌名册。 */
export function __setBotsForTest(next: readonly Bot[]) {
  started = true;
  set(next);
}

export function createBot(name: string, soul: string, agent: string): Promise<Bot> {
  return invoke<Bot>("bot_create", { name, soul, agent }).then((b) => { void refreshBots(); return b; });
}

export function botDetail(id: string): Promise<BotDetail> {
  return invoke<BotDetail>("bot_detail", { id });
}

export function updateBot(id: string, name: string, soul: string): Promise<BotDetail> {
  return invoke<BotDetail>("bot_update", { id, name, soul }).then((d) => { void refreshBots(); return d; });
}

export function forgetBotMemory(id: string, line: string): Promise<BotDetail> {
  return invoke<BotDetail>("bot_forget", { id, line }).then((d) => { void refreshBots(); return d; });
}

export function undoBotChange(id: string, change: string): Promise<BotDetail> {
  return invoke<BotDetail>("bot_undo", { id, change }).then((d) => { void refreshBots(); return d; });
}

/** bot 的长期会话：家目录里最近活动的那一条；没有为 null（调用方去新建）。 */
export function botSession(id: string): Promise<number | null> {
  return invoke<number | null>("bot_session", { id });
}

// ═══ 设置页与新建弹窗的打开通道：侧栏发请求，ChatWindow（设置页）和 NewBotHost（弹窗）各自接。

/** 打开某个 bot 的设置页（对话窗主区整页，见 chat/useMainPages）。 */
export const OPEN_BOT_PAGE_EVENT = "meowo:open-bot-page";

export function openBotPage(id: string) {
  window.dispatchEvent(new CustomEvent(OPEN_BOT_PAGE_EVENT, { detail: id }));
}

let newBotOpen = false;
const newBotListeners = new Set<() => void>();

function setNewBotOpen(next: boolean) {
  newBotOpen = next;
  for (const fn of newBotListeners) fn();
}

export function openNewBot() { setNewBotOpen(true); }
export function closeNewBot() { setNewBotOpen(false); }

export function useNewBotOpen(): boolean {
  return useSyncExternalStore(
    (fn) => { newBotListeners.add(fn); return () => { newBotListeners.delete(fn); }; },
    () => newBotOpen,
    () => newBotOpen,
  );
}

/** 头像色相：按 id 散列，同一个 bot 每次同色（色块同亮度同鲜艳度，只换色相）。 */
export function botHue(id: string): number {
  let h = 0;
  for (const c of id) h = (h * 31 + c.charCodeAt(0)) >>> 0;
  return h % 360;
}

/** 能当 bot 的 agent id（后端按插件能力判断）。 */
export function botAgents(): Promise<string[]> {
  return invoke<string[]>("bot_agents");
}
