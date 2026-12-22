// WebView2 的 localStorage.setItem 返回时，遇到宿主崩溃仍可能丢失最后几秒的写入。
// 只在桌面对话窗启用。启动时补回丢失的条目，输入时沿用原有防抖，切换时等事务完成。
let db: IDBDatabase | undefined;
let desktop = false;
const store = "drafts";
type Entry = { key: string; value: string };

function timestamp(value: string | null): number {
  try { return Number(JSON.parse(value ?? "null")?.at) || 0; } catch { return 0; }
}

export async function restoreDesktopDrafts(prefix: string): Promise<void> {
  desktop = true;
  // 浏览器禁用了存储或升级被别的窗口卡住时，仍允许按原路径打开对话。
  await new Promise<void>((resolve) => {
    let completed = false;
    const finish = () => {
      completed = true;
      clearTimeout(timer);
      resolve();
    };
    const timer = setTimeout(finish, 1500);
    const open = indexedDB.open("meowo-chat-drafts", 1);
    open.onupgradeneeded = () => open.result.createObjectStore(store, { keyPath: "key" });
    open.onerror = open.onblocked = finish;
    open.onsuccess = () => {
      const connection = open.result;
      if (completed) { connection.close(); return; }
      connection.onversionchange = () => { connection.close(); db = undefined; };
      const read = connection.transaction(store).objectStore(store).getAll();
      read.onerror = () => { connection.close(); finish(); };
      read.onsuccess = () => {
        if (completed) { connection.close(); return; }
        db = connection;
        try {
          for (const { key, value } of read.result as Entry[]) {
            if (key.startsWith(prefix) && timestamp(value) > timestamp(localStorage.getItem(key))) {
              localStorage.setItem(key, value);
            }
          }
        } catch {
          window.dispatchEvent(new Event("draft-save-error"));
        } finally { finish(); }
      };
    };
  }).catch(() => {});
}

export async function commitDesktopDraft(key: string, value: string | null, stale: string[]): Promise<boolean> {
  const connection = db;
  if (!connection) return !desktop || value === null;
  return new Promise<boolean>((resolve) => {
    const tx = connection.transaction(store, "readwrite", { durability: "strict" });
    const drafts = tx.objectStore(store);
    tx.oncomplete = () => resolve(true);
    tx.onabort = () => resolve(false);
    if (value === null) drafts.delete(key);
    else drafts.put({ key, value });
    for (const removed of stale) drafts.delete(removed);
  }).catch(() => false);
}
