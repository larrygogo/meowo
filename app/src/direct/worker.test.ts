import { readFileSync } from "node:fs";
import { join } from "node:path";
import { beforeAll, expect, it, vi } from "vitest";

type Socket = { tag: string; sent: string[]; closed?: [number, string]; attachment?: unknown; readyState: number;
  send(m: string): void; close(code: number, reason: string): void; serializeAttachment(a: unknown): void; deserializeAttachment(): unknown };

function socket(tag: string): Socket {
  return {
    tag, sent: [], readyState: 1,
    send(m) { this.sent.push(m); },
    close(code, reason) { this.closed = [code, reason]; this.readyState = 3; },
    serializeAttachment(a) { this.attachment = a; },
    deserializeAttachment() { return this.attachment; },
  };
}

let Room: new (ctx: unknown, env: unknown) => { webSocketMessage(ws: Socket, m: string): void };
beforeAll(() => {
  vi.stubGlobal("WebSocketRequestResponsePair", class {});
  vi.stubGlobal("WebSocket", { OPEN: 1 });
  // Workers 运行时模块在 Node 里不存在：去掉导入和导出后，把基类作为参数交给同一份源码。
  const source = readFileSync(join(__dirname, "../../direct/worker.mjs"), "utf8")
    .replace(/^import .*$/m, "")
    .replace("export default", "const worker =")
    .replace("export class Room", "class Room");
  class DurableObject { constructor(public ctx: unknown, public env: unknown) {} }
  ({ Room } = new Function("DurableObject", source + "\nreturn { Room };")(DurableObject));
});

function room() {
  const sockets: Socket[] = [];
  const ctx = {
    setWebSocketAutoResponse() {},
    getTags: (ws: Socket) => [ws.tag],
    getWebSockets: (tag?: string) => sockets.filter(ws => !tag || ws.tag === tag),
  };
  return { sockets, room: new Room(ctx, {}) };
}

const id = "a".repeat(32);
const body = "B".repeat(44);

it("手机先问中转再发邀请；电脑答复问询时不关闭连接，答复邀请后才关闭", () => {
  const { sockets, room: r } = room();
  const host = socket("host");
  const guest = socket(id);
  sockets.push(host, guest);
  r.webSocketMessage(guest, id + "~" + body);
  expect(host.sent).toEqual([id + "~" + body]);
  r.webSocketMessage(host, id + "~" + body);
  expect(guest.sent).toEqual([id + "~" + body]);
  expect(guest.closed).toBeUndefined();
  // 电脑不能借问询通道反复推消息。
  r.webSocketMessage(host, id + "~" + body);
  expect(guest.sent).toHaveLength(1);
  r.webSocketMessage(guest, id + body);
  r.webSocketMessage(host, id + body);
  expect(guest.sent).toEqual([id + "~" + body, id + body]);
  expect(guest.closed).toEqual([1000, "answered"]);
});

it("旧手机页只发邀请也照常建连；同一手机不能重复问询或重复邀请", () => {
  const { sockets, room: r } = room();
  const host = socket("host");
  const old = socket(id);
  sockets.push(host, old);
  r.webSocketMessage(old, id + body);
  r.webSocketMessage(host, id + body);
  expect(old.sent).toEqual([id + body]);
  const again = socket("b".repeat(32));
  sockets.push(again);
  const other = "b".repeat(32);
  r.webSocketMessage(again, other + "~" + body);
  r.webSocketMessage(again, other + "~" + body);
  expect(again.closed).toEqual([1008, "duplicate"]);
  // 电脑没收到问询时，不能主动往手机推中转消息。
  const silent = socket("c".repeat(32));
  sockets.push(silent);
  r.webSocketMessage(host, "c".repeat(32) + "~" + body);
  expect(silent.sent).toEqual([]);
});
