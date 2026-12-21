import { useRef, useState } from "react";
import { formatBackendError } from "../../i18n/errors";

type Entry<T> = { loading: boolean; error: string | null; data: T | null };

/** 同一目录或文件的刷新可能乱序返回。按路径只接收最后一次请求，其他路径互不影响。
 *  文件和图片按访问顺序淘汰，目录树要保留展开的祖先。根目录切换由面板的 key 隔离。 */
export function usePathReads<T>(read: (rel: string) => Promise<T>, locale: string, limit = Infinity) {
  const [entries, setEntries] = useState(new Map<string, Entry<T>>());
  const requests = useRef(new Map<string, symbol>());

  function store(rel: string, entry: Entry<T>) {
    setEntries((prev) => {
      const next = new Map(prev);
      next.delete(rel);
      next.set(rel, entry);
      if (next.size > limit) next.delete(next.keys().next().value as string);
      return next;
    });
  }

  function load(rel: string, force = false) {
    const cached = entries.get(rel);
    if (!force) {
      if (requests.current.has(rel)) return;
      if (cached?.data != null) {
        if (Number.isFinite(limit)) store(rel, cached);
        return;
      }
    }
    const id = Symbol();
    requests.current.set(rel, id);
    if (cached?.data == null) store(rel, { loading: true, error: null, data: null });
    const finish = (entry: Entry<T>) => {
      if (requests.current.get(rel) !== id) return;
      requests.current.delete(rel);
      store(rel, entry);
    };
    read(rel).then(
      (data) => finish({ loading: false, error: null, data }),
      (error) => finish({ loading: false, error: formatBackendError(error, locale), data: null }),
    );
  }

  function accept(rel: string, data: T) {
    requests.current.delete(rel);
    store(rel, { loading: false, error: null, data });
  }

  function invalidate(rel: string) {
    const matches = (key: string) => key === rel || key.startsWith(rel + "/");
    for (const key of requests.current.keys()) if (matches(key)) requests.current.delete(key);
    setEntries((prev) => new Map([...prev].filter(([key]) => !matches(key))));
  }

  return { entries, load, accept, invalidate };
}
