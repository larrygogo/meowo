import { invoke } from "@tauri-apps/api/core";

type Route = { local: string; internal: number; address: string; external: number; handle: string };

function credentials(sdp: string) {
  const ufrag = /^a=ice-ufrag:([^\s]+)$/m.exec(sdp)?.[1];
  const password = /^a=ice-pwd:([^\s]+)$/m.exec(sdp)?.[1];
  return ufrag && password ? { ufrag, password } : null;
}

// 在原有候选之外追加路由器实际分配的地址。凭据取自本次加密协商，仅交给本机。
export async function mapDirectPort(
  peer: RTCPeerConnection,
  key: string,
  offer: string,
  answer: string,
  gatheredAnswer: Promise<string> = Promise.resolve(answer),
) {
  const local = credentials(answer);
  const remote = credentials(offer);
  if (!local || !remote || peer.signalingState === "closed") return null;
  // 网关探测不需要等 ICE 收集结束。两者并行可以把不支持 NAT-PMP 的网络
  // 的超时隐藏在 ICE 收集里，避免它额外占用一次建连等待。
  const routeTask = invoke<Route | null>("direct_port_open", { key, local, remote }).catch(() => null);
  let route: Route | null;
  let finalAnswer: string;
  try {
    [finalAnswer, route] = await Promise.all([gatheredAnswer, routeTask]);
  } catch (error) {
    // gather 失败时映射可能稍后才返回，不能留下仍在续租的端口。
    void routeTask.then(lateRoute => {
      if (lateRoute) void invoke("direct_port_close", { handle: lateRoute.handle }).catch(() => {});
    });
    throw error;
  }
  if (!route) return null;
  let closed = false;
  const close = () => {
    if (closed) return;
    closed = true;
    void invoke("direct_port_close", { handle: route.handle }).catch(() => {});
  };
  try {
    // 给本机专用 UDP 套接字发一条 ICE 检查。只有通过双方校验的套接字才传递加密数据。
    await peer.addIceCandidate({
      candidate: `candidate:meowo1 1 udp 16777215 ${route.local} ${route.internal} typ host`,
      sdpMLineIndex: 0,
    });
    const extra = `a=candidate:meowo2 1 udp 16777215 ${route.address} ${route.external} typ srflx raddr 0.0.0.0 rport 0\r\n`;
    const end = finalAnswer.indexOf("a=end-of-candidates");
    const sdp = end >= 0 ? finalAnswer.slice(0, end) + extra + finalAnswer.slice(end) : finalAnswer.trimEnd() + "\r\n" + extra;
    return { answer: sdp, close };
  } catch {
    close();
    return null;
  }
}
