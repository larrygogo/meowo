// 手机远程 UI 的唯一门控标志。移动端入口(src/mobile/main.tsx)在渲染任何组件前置位,
// 桌面各窗永远读到 false——共享组件(ChatWindow/ChatSidebar/NewSessionPage)据此裁掉
// 宿主执行类入口(终端视图/GitDiff/目录浏览/设置窗),桌面行为逐字不变。
//
// 单一标志刻意集中在这里:门控点散落在多个组件里,靠一个纯函数收口,便于审计「远程隐藏了什么」,
// 也让样式作用域(body.remote-ui)与逻辑门控共用同一判据,不产生第二处真值来源。

const FLAG = "__MEOWO_REMOTE__";

/** 置位远程模式。仅移动端入口在 import 副作用最早期调用一次。 */
export function markRemoteUi(): void {
  (globalThis as Record<string, unknown>)[FLAG] = true;
  if (typeof document !== "undefined") {
    document.body.classList.add("remote-ui");
  }
}

/** 是否运行在手机远程 UI。桌面所有窗恒为 false。 */
export function remoteUi(): boolean {
  return (globalThis as Record<string, unknown>)[FLAG] === true;
}

/** open_new_session_window 在远程转成的页内导航事件（transport 派发、mobile 入口渲染
 *  sheet、ChatWindow 借它收窄屏抽屉）。放这里而非 mobile/transport：桌面组件也要监听,
 *  不能反向 import 移动端模块。 */
export const NEW_SESSION_EVENT = "meowo:remote-new-session";

/** 远程页内「选中这条会话」的导航事件（detail = 会话 id，可为临时负 id）：ChatWindow 监听后走侧栏
 *  点选同一条 resetTo 通道。原先由手机旧表单浮层在启动成功后派发；2026-12-04 起手机新建也走
 *  新建页（NewSessionPage），启动成功经 onLaunched 直接选中，眼下没有派发方。 */
export const SELECT_SESSION_EVENT = "meowo:remote-select-session";

/** settings-changed 的远程替身:Tauri push 事件到不了浏览器,mobile 入口轮询 get_settings
 *  发现变化后派发此 DOM 事件(detail = 完整 Settings),appearance/i18n 等共享消费方在
 *  remoteUi() 下额外订阅它——桌面改主题/语言,手机不再要刷新才跟上。 */
export const REMOTE_SETTINGS_EVENT = "meowo:remote-settings-changed";

/** 请 mobile 入口立刻拉一次设置、不等 12s 那一拍（transport 在改设置的命令成功后派发）：
 *  手机上点「固定」后，图钉和菜单里的「取消固定」要马上跟上。 */
export const REMOTE_SETTINGS_PULL_EVENT = "meowo:remote-settings-pull";

/** 图片加载失败的页内通知（ImageRef 派发、transport 监听）。<img> 拿不到 HTTP 状态码，
 *  分不清「凭据过期」与「文件真没了」，所以交给 transport 重领 /file 降级凭据来判别：
 *  桌面端重启后主 token 不变而降级凭据换代，开着的手机页拿旧凭据读图全 401，此前
 *  图片一律定格成文件名徽章、要手动刷新才恢复。桌面没有监听者，派发即 no-op。 */
export const IMAGE_LOAD_FAILED_EVENT = "meowo:image-load-failed";

/** 降级凭据换代后的页内通知（transport 派发、已失败的 ImageRef 监听后重试一次）。
 *  只在凭据**真的变了**才发：文件确实不在时重领拿到同一值，不发，避免失败→重试死循环。 */
export const FILE_TOKEN_REFRESHED_EVENT = "meowo:file-token-refreshed";
