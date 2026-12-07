/// 一颗按钮同时挂两个 ref（菜单 hook 的锚点 + 命令面板要点的那颗）。useRef 出来的 RefObject
/// 在类型上只读，运行时就是普通对象。
export function assignRef<T>(ref: { readonly current: T | null }, node: T | null) {
  (ref as { current: T | null }).current = node;
}
