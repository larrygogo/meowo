/**
 * 「点外面关浮层」的那一下点击只用来关浮层，不再落到下面的元素上（系统菜单同款行为）。
 *
 * 浮层在 pointerdown 时就关了，可同一次点击随后的 click 还会照常派发：点在下面的折叠区上，
 * 浮层关了的同时折叠区也被展开（2026-12-05 用户反馈）。这里在 pointerdown 时调用，吃掉这次
 * 手势里的 click；手势没产生 click（拖动、滚动、触屏取消）也会在手势结束后撤掉，不会误吃下一次点击。
 * 焦点照常移动：焦点在 pointerdown/mousedown 时就变了，不受影响。
 */
export function swallowDismissClick(): void {
  const onClick = (event: MouseEvent) => {
    event.preventDefault();
    event.stopPropagation();
    disarm();
  };
  const onEnd = () => {
    // click 在 pointerup 之后同步派发；放到下一个任务再撤，确保它先被吃掉。
    window.setTimeout(disarm, 0);
  };
  function disarm() {
    window.removeEventListener("click", onClick, true);
    window.removeEventListener("pointerup", onEnd, true);
    window.removeEventListener("pointercancel", onEnd, true);
    window.removeEventListener("pointerdown", disarm, true);
    window.removeEventListener("keydown", disarm, true);
  }
  window.addEventListener("click", onClick, true);
  window.addEventListener("pointerup", onEnd, true);
  window.addEventListener("pointercancel", onEnd, true);
  // 兜底：下一次按下时还没撤（没收到 pointerup），先撤掉，不跨手势吃点击。
  // 调用方在 document 的捕获阶段里调本函数，window 的捕获阶段已经过去，不会撤到当前这一下。
  window.addEventListener("pointerdown", disarm, true);
  // 键盘触发的 click（Enter/空格按按钮）前面没有 pointerdown：先按键就撤，免得吃掉它。
  window.addEventListener("keydown", disarm, true);
}
