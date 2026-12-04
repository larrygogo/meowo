// 对话正文里提到的路径在不在：存在的才画成可点的链接，不存在或还没问到的留作普通代码。
//
// 原先所有长得像路径的行内代码都做成链接，点了才问后端，不存在就在句子中间插一个红色「路径不存在 ×」
//（2026-12-04 用户实拍：`work-log/performance/2026-11.md` 相对的是另一个目录）。现在不等点击先问一批，
// 答案按「会话目录 + 路径」缓存，所有消息共用（做法取自 Orca native-chat 的
// native-chat-file-link-existence：没点就先查、不存在的不加下划线、问不到不当成不存在，MIT）。
// 回合结束时文件可能刚被写出来，recheckPathLinks 把答过「不存在」的再问一遍。
import { useEffect, useRef, useSyncExternalStore } from "react";
import { terminalPathsExist } from "../api";

const answers = new Map<string, boolean>();
const listeners = new Map<string, Set<() => void>>();
const queued = new Map<string, { cwd: string; path: string }>();
const inFlight = new Set<string>();
let timer: ReturnType<typeof setTimeout> | null = null;

const keyOf = (cwd: string, path: string) => `${cwd}\u0000${path}`;

function notify(key: string) {
  for (const listener of listeners.get(key) ?? []) listener();
}

function flush() {
  timer = null;
  const byCwd = new Map<string, string[]>();
  for (const { cwd, path } of queued.values()) {
    const list = byCwd.get(cwd) ?? [];
    list.push(path);
    byCwd.set(cwd, list);
  }
  queued.clear();
  for (const [cwd, paths] of byCwd) {
    for (const path of paths) inFlight.add(keyOf(cwd, path));
    void terminalPathsExist(cwd, paths).then(
      (found) => paths.forEach((path, index) => {
        const key = keyOf(cwd, path);
        inFlight.delete(key);
        const exists = Array.isArray(found) && found[index] === true;
        if (answers.get(key) === exists) return;
        answers.set(key, exists);
        notify(key);
      }),
      // 问不到（后端出错）不等于文件不在：不记答案，下次渲染或回合结束再问。
      () => paths.forEach((path) => inFlight.delete(keyOf(cwd, path))),
    );
  }
}

function ask(cwd: string, path: string) {
  const key = keyOf(cwd, path);
  if (inFlight.has(key) || queued.has(key)) return;
  queued.set(key, { cwd, path });
  // 一条消息里的路径、同一屏的多条消息攒成一批再问。
  timer ??= setTimeout(flush, 30);
}

/** 这条路径在不在：true 存在、false 不存在、undefined 还没问到。 */
export function usePathExists(cwd: string, path: string): boolean | undefined {
  const key = keyOf(cwd, path);
  const exists = useSyncExternalStore(
    (listener) => {
      const set = listeners.get(key) ?? new Set();
      set.add(listener);
      listeners.set(key, set);
      return () => {
        set.delete(listener);
        if (set.size === 0) listeners.delete(key);
      };
    },
    () => answers.get(key),
  );
  useEffect(() => {
    if (!answers.has(key)) ask(cwd, path);
  }, [key, cwd, path]);
  return exists;
}

/** 回合结束：把屏上答过「不存在」的路径再问一遍（这一回合可能刚写出来）。 */
export function recheckPathLinks() {
  for (const key of listeners.keys()) {
    if (answers.get(key) !== false) continue;
    const at = key.indexOf("\u0000");
    ask(key.slice(0, at), key.slice(at + 1));
  }
}

/** 时间线用：回合从进行中变成结束的那一刻再问一遍。 */
export function useRecheckPathLinksWhenSettled(activity: string) {
  const previous = useRef(activity);
  useEffect(() => {
    if (previous.current !== "idle" && activity === "idle") recheckPathLinks();
    previous.current = activity;
  }, [activity]);
}

/** 点开时发现已经不在了（被删、被移走）：记下来，链接退回普通代码。 */
export function markPathMissing(cwd: string, path: string) {
  const key = keyOf(cwd, path);
  if (answers.get(key) === false) return;
  answers.set(key, false);
  notify(key);
}

/** 测试用：清空缓存。 */
export function resetPathLinks() {
  answers.clear();
  queued.clear();
  inFlight.clear();
  if (timer) clearTimeout(timer);
  timer = null;
}
