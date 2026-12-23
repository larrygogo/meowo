const encoder = new TextEncoder();

export function directKeyFromLink(text: string, origin: string): string | null {
  try {
    const url = new URL(text);
    if (url.origin !== origin || url.pathname !== "/" || url.search) return null;
    return /^#direct=([a-f0-9]{64})$/.exec(url.hash)?.[1] ?? null;
  } catch {
    return null;
  }
}

export function hex(bytes: Uint8Array): string {
  return Array.from(bytes, b => b.toString(16).padStart(2, "0")).join("");
}

export async function signalKeys(secret: string) {
  if (!/^[a-f0-9]{64}$/.test(secret)) throw new Error("remote/unauthorized");
  const digest = (purpose: string) => crypto.subtle.digest("SHA-256", encoder.encode("meowo/v1/" + purpose + "/" + secret));
  const room = hex(new Uint8Array(await digest("room")));
  const cipher = await crypto.subtle.importKey("raw", await digest("signal"), "AES-GCM", false, ["encrypt", "decrypt"]);
  return { room, cipher };
}

export type SignalKeys = Awaited<ReturnType<typeof signalKeys>>;

// SDP 内的 DTLS 指纹决定和谁建立直连。绑定方向和本次邀请，拒绝篡改和串线。
export async function sealSignal(keys: SignalKeys, context: string, sdp: string): Promise<string> {
  const iv = crypto.getRandomValues(new Uint8Array(12));
  const data = await crypto.subtle.encrypt({ name: "AES-GCM", iv, additionalData: encoder.encode(context) }, keys.cipher, encoder.encode(sdp));
  return btoa(String.fromCharCode(...iv, ...new Uint8Array(data)));
}

export async function openSignal(keys: SignalKeys, context: string, message: string): Promise<string> {
  if (message.length > 32768) throw new Error("remote/bad_payload");
  const data = Uint8Array.from(atob(message), c => c.charCodeAt(0));
  const sdp = await crypto.subtle.decrypt({ name: "AES-GCM", iv: data.subarray(0, 12), additionalData: encoder.encode(context) }, keys.cipher, data.subarray(12));
  return new TextDecoder().decode(sdp);
}
