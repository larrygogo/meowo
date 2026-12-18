import { DurableObject } from "cloudflare:workers";

// 房间是配对密钥的单向摘要。每个手机 WebSocket 可以先问一次中转凭据（id 后带 ~），
// 再提交一份加密邀请，电脑答复邀请后关闭。会话数据始终走 RTCDataChannel。
const route = /^\/signal\/([0-9a-f]{64})\/(host|[0-9a-f]{32})$/;

export default {
  fetch(request, env) {
    const url = new URL(request.url);
    const match = route.exec(url.pathname);
    if (!match || url.search || request.headers.get("Upgrade")?.toLowerCase() !== "websocket") {
      return new Response(null, { status: 404 });
    }
    const origin = request.headers.get("Origin");
    const local = ["127.0.0.1", "localhost"].includes(url.hostname);
    const hostOrigins = ["http://tauri.localhost", "https://tauri.localhost", "tauri://localhost", "http://localhost:1268"];
    if (!local && (match[2] === "host" ? !hostOrigins.includes(origin) : origin !== url.origin)) {
      return new Response(null, { status: 403 });
    }
    return env.ROOMS.getByName(match[1]).fetch(request);
  },
};

export class Room extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    // 空闲的电脑连接由运行时应答，房间可以休眠。
    ctx.setWebSocketAutoResponse(new WebSocketRequestResponsePair("ping", "pong"));
  }

  fetch(request) {
    const tag = route.exec(new URL(request.url).pathname)[2];
    const existing = this.ctx.getWebSockets(tag);
    if (tag === "host") {
      for (const stale of existing) stale.close(1000, "replaced");
    } else if (existing.length || this.ctx.getWebSockets().length >= 9) {
      return new Response(null, { status: 429 });
    }
    const [client, server] = Object.values(new WebSocketPair());
    this.ctx.acceptWebSocket(server, [tag]);
    return new Response(null, { status: 101, webSocket: client });
  }

  webSocketMessage(socket, message) {
    if (typeof message !== "string" || message.length > 32768) return socket.close(1009, "size");
    const [tag] = this.ctx.getTags(socket);
    const id = message.slice(0, 32);
    const hello = message[32] === "~";
    if (!/^[a-f0-9]{32}$/.test(id) || !/^[A-Za-z0-9+/]{40,}={0,2}$/.test(message.slice(hello ? 33 : 32))) {
      return socket.close(1008, "invalid");
    }
    if (tag === "host") {
      const [guest] = this.ctx.getWebSockets(id);
      const state = guest?.deserializeAttachment() ?? {};
      if (!guest || guest.readyState !== WebSocket.OPEN) return;
      if (hello && state.hello && !state.relayed && !state.offered) {
        guest.serializeAttachment({ ...state, relayed: true });
        guest.send(message);
      } else if (!hello && state.offered) {
        guest.send(message);
        guest.close(1000, "answered");
      }
      return;
    }
    const state = socket.deserializeAttachment() ?? {};
    if (tag !== id || state.offered || (hello && state.hello)) return socket.close(1008, "duplicate");
    const host = this.ctx.getWebSockets("host").find(ws => ws.readyState === WebSocket.OPEN);
    if (!host) return socket.close(4004, "offline");
    socket.serializeAttachment({ ...state, [hello ? "hello" : "offered"]: true });
    host.send(message);
  }

  webSocketClose(socket) {
    socket.close(1000);
  }
}
