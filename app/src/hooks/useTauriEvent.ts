import { useEffect, useRef } from "react";
import { listen, type Event } from "@tauri-apps/api/event";

/**
 * Subscribe once per event name while always invoking the latest render's handler.
 *
 * Tauri resolves `listen` asynchronously. The disposed branch closes the small race
 * where a component unmounts before registration finishes, which otherwise leaks a
 * listener for the rest of the window lifetime.
 *
 * `enabled` 为 false 时不订阅（翻成 false 时注销、翻回 true 时重订）：有的订阅只在特定形态下
 * 才该存在（如只有更新窗口听 update-mode-changed、远程页不订 Tauri 事件），用它代替各处手写的
 * 条件 listen，保持「不该听时根本不注册」的原语义，而不是注册了再在回调里忽略。
 */
export function useTauriEvent<T>(event: string, handler: (event: Event<T>) => void, enabled = true): void {
  const handlerRef = useRef(handler);
  handlerRef.current = handler;

  useEffect(() => {
    if (!enabled) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;

    try {
      void listen<T>(event, (incoming) => {
        // 卸载早于注册完成的窗口里到达的事件不再交给已卸载的组件（原来各处手写的 alive 判断）。
        if (!disposed) handlerRef.current(incoming);
      })
        .then((dispose) => {
          if (disposed) dispose();
          else unlisten = dispose;
        })
        // 注册失败意味着该事件从此收不到（如 login-done 会让登录流程永久挂起），
        // 至少留下线索。
        .catch((error) => console.error(`listen(${event}) 注册失败`, error));
    } catch (error) {
      // 真实 Tauri 里 listen 是 async，不会同步抛；这里兜的是测试或非 Tauri 环境里同步抛错的
      // mock，别让一个订阅失败把整棵组件树带崩（原来 ForgeBar 等四处各自包了 try/catch）。
      console.error(`listen(${event}) 注册失败`, error);
    }

    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [event, enabled]);
}
