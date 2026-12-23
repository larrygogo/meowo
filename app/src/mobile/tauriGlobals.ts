// 手机页在 Tauri 写的宿主里打开时（Meowo 手机客户端 meowo-mobile、Meowo 自己的面板浏览器），宿主会往
// 页面注入 `window.__TAURI_INTERNALS__`、`window.__TAURI_EVENT_PLUGIN_INTERNALS__`，都是不可写、
// 不可重配的属性。transport 的 mockIPC 要整体赋值它们，赋值抛 TypeError，手机页白屏（2026-12-06 在
// 面板浏览器里实测）。手机页从来不用宿主的 IPC，所以构建时把本包里对这类全局的引用整体改名
// （`__TAURI_xxx_INTERNALS__` → `__MEOWO_REMOTE_xxx_INTERNALS__`），mock 落在自己的全局上，与宿主注入的
// 互不相干；普通浏览器里行为不变。由 vite.mobile.config.ts 的 renderChunk 调用，只作用于手机构建。
// 只认以 INTERNALS__ 结尾的名字：`__TAURI_TO_IPC_KEY__` 之类是 Symbol 描述，不是全局。
const TAURI_GLOBAL_RE = /__TAURI_((?:[A-Z]+_)*)INTERNALS__/g;

export function isolateTauriGlobals(code: string): string {
  return code.replace(TAURI_GLOBAL_RE, "__MEOWO_REMOTE_$1INTERNALS__");
}
