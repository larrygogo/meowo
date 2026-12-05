/**
 * 「点外面关浮层」的那一下点击只用来关浮层，不再落到下面的元素上（系统菜单同款行为）。
 *
 * 浮层在 pointerdown 时就关了，可同一次点击随后的 click 还会照常派发：点在下面的折叠区上，
 * 浮层关了的同时折叠区也被展开（2026-12-05 用户反馈）。这里在 pointerdown 时调用，吃掉这次
 * 手势里的 click。焦点照常移动：焦点在 pointerdown/mousedown 时就变了，不受影响。
 *
 * 什么时候撤：
 * - 吃到这一下 click 就撤。
 * - 不能按「松手后下一个任务」撤：触屏上 click 是松手后另起任务补发的（iOS Safari 尤其晚），
 *   那样撤得比 click 早，手机上照样点穿（2026-12-05 用户在手机上实测仍点穿）。
 * - 这一下没产生 click（拖动、滚动、触屏取消）：下一次按下或按键时撤——键盘触发的 click
 *   （Enter/空格按按钮）前面没有 pointerdown，先按键就撤，免得吃掉它。
 * - 保底：松手后 1 秒还没等到 click 也撤，防止被脚本触发的 click 误吃。
 */
const CLICK_WAIT_MS = 1000;

/** 还挂着的拦截，测试收尾时一并撤掉（真实环境里每次点击前都有按下，按下即撤）。 */
const armed = new Set<() => void>();

/** 测试专用：撤掉所有还挂着的拦截，免得上一个用例的拦截吃掉下一个用例的 fireEvent.click。 */
export function disarmDismissClicksForTest(): void {
  for (const disarm of [...armed]) disarm();
}

export function swallowDismissClick(): void {
  let timer: number | undefined;
  const onClick = (event: MouseEvent) => {
    event.preventDefault();
    event.stopPropagation();
    disarm();
  };
  const onEnd = () => {
    if (timer === undefined) timer = window.setTimeout(disarm, CLICK_WAIT_MS);
  };
  function disarm() {
    armed.delete(disarm);
    if (timer !== undefined) window.clearTimeout(timer);
    window.removeEventListener("click", onClick, true);
    window.removeEventListener("pointerup", onEnd, true);
    window.removeEventListener("pointercancel", onEnd, true);
    window.removeEventListener("pointerdown", disarm, true);
    window.removeEventListener("keydown", disarm, true);
  }
  armed.add(disarm);
  window.addEventListener("click", onClick, true);
  window.addEventListener("pointerup", onEnd, true);
  window.addEventListener("pointercancel", onEnd, true);
  // 调用方在 document 上监听 pointerdown 时调本函数，window 捕获段那时已经过去，不会撤到当前这一下。
  window.addEventListener("pointerdown", disarm, true);
  window.addEventListener("keydown", disarm, true);
}
