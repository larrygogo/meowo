// 手机远程页的根。从 main.tsx 拆出来是为了让截图 harness（visual/mobile.tsx）挂同一棵树。
// 这个模块自身不能有会 invoke 的副作用：ChatWindow 用 React.lazy 延迟到渲染期加载，
// 那时 main.tsx 的 markRemoteUi + installRemoteTransport 早已就位。
// 新建会话：桥把 open_new_session_window 转成页内事件，由 ChatWindow 打开和桌面同一张新建页
// （useMainPages）。2026-12-04 之前这里叠的是一张填表浮层（NewSessionPanel），已删。
import React from "react";

const ChatWindow = React.lazy(() =>
  import("../views/ChatWindow").then((m) => ({ default: m.ChatWindow })),
);

export function RemoteApp() {
  return <ChatWindow />;
}
