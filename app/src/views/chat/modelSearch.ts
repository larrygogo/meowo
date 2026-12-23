import { useEffect, useId, useRef, useState, type ChangeEvent, type KeyboardEvent } from "react";
import { imeComposing } from "../../ime";

// 型号里的连字符、斜杠和空格常随来源而变。数字之间保留版本边界，5-5 能搜到 5.5，55 不会误中。
function searchKey(value: string): string {
  return value.toLowerCase()
    .replace(/(\d)[\s._:/-]+(?=\d)/g, "$1\u0001")
    .replace(/[\s._:/-]+/g, "");
}

export function modelMatcher(query: string) {
  const terms = query.split(/\s+/).map(searchKey).filter(Boolean);
  if (!terms.length) return null;
  return (...fields: (string | null | undefined)[]) => {
    const text = searchKey(fields.join("\0"));
    return terms.every((term) => text.includes(term));
  };
}

// 按整份清单区分同名项，搜到只剩一行时仍能核实来源。同一来源有多个版本时再显示完整 id。
export function modelDetails(items: readonly { id: string; label: string; modelId?: string }[]) {
  const names = new Map<string, string[]>();
  for (const item of items) {
    const same = names.get(item.label) ?? [];
    same.push(item.modelId ?? item.id);
    names.set(item.label, same);
  }
  const details = new Map<string, string>();
  for (const ids of names.values()) {
    if (ids.length < 2) continue;
    const sources = ids.map((id) => id.split("/")[0]);
    const unique = new Set(sources).size === ids.length;
    ids.forEach((id, i) => details.set(id, unique ? sources[i] : id));
  }
  return details;
}

// 搜索时焦点留在输入框，按渲染后的分组顺序导航。回车复用行的点击逻辑，避免绕过禁用和当前项判断。
export function useModelNavigation(rows: readonly { id: string }[], currentId: string | null, query: string, setQuery: (value: string) => void) {
  const listId = useId();
  const input = useRef<HTMLInputElement>(null);
  const [cursor, setCursor] = useState<string | null>(null);
  const index = new Map(rows.map(({ id }, i) => [id, i]));
  const start = cursor ?? (searchKey(query) ? null : currentId);
  const position = start === null ? 0 : index.get(start) ?? 0;
  const highlighted = rows[position]?.id;
  const rowId = (id: string) => listId + "-" + index.get(id);
  const activeId = highlighted !== undefined ? rowId(highlighted) : undefined;
  useEffect(() => {
    if (!activeId) return;
    const row = document.getElementById(activeId);
    const list = document.getElementById(listId);
    if (!row || !list) return;
    // 只滚清单，scrollIntoView 可能带动新建页一起滚，触发外部滚动关闭菜单。
    const reveal = () => {
      const box = row.getBoundingClientRect();
      const area = list.getBoundingClientRect();
      if (box.top < area.top) list.scrollTop += box.top - area.top;
      else if (box.bottom > area.bottom) list.scrollTop += box.bottom - area.bottom;
    };
    reveal();
    // 手机软键盘会在输入框获得焦点之后再收窄可视区。
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(reveal);
    observer.observe(list);
    return () => observer.disconnect();
  }, [activeId, listId, highlighted, query]);

  const change = (value: string) => {
    setQuery(value);
    setCursor(null);
  };
  const onKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (imeComposing(event)) { event.stopPropagation(); return; }
    if (event.key === "Tab" || event.key === "Escape") return;
    // useMenuPopup 的首字母跳转、Home/End 需要让位给文本编辑。
    event.stopPropagation();
    if (event.key === "Enter") {
      event.preventDefault();
      if (activeId && !event.repeat) document.getElementById(activeId)?.click();
    } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      if (highlighted === undefined) return;
      const next = position + (event.key === "ArrowDown" ? 1 : -1);
      setCursor(rows[(next + rows.length) % rows.length].id);
    }
  };
  return {
    listId,
    inputProps: {
      ref: input, value: query, onKeyDown, autoComplete: "off", spellCheck: false,
      "aria-controls": listId, "aria-activedescendant": activeId,
      onChange: (event: ChangeEvent<HTMLInputElement>) => change(event.target.value),
    },
    rowProps: (id: string) => ({ id: rowId(id), "data-highlighted": id === highlighted || undefined }),
    clear: (focus = true) => { change(""); if (focus) input.current?.focus(); },
  };
}
