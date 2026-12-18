import {
  type Env,
  type Context,
  type State,
  type Data,
  type Socket,
  type Result,
  empty,
  ensure,
  parse,
  text,
  json,
  failure,
} from "./schema.js";
import { maintain, rate, snapshot, depart } from "./model.js";
import { redeem, refresh, authorize, admin } from "./auth.js";
import { rtc } from "./rtc.js";
import { flush } from "./upstream.js";
import { attach, bound, handle, emit, notify } from "./presence.js";

declare const WebSocketPair: new () => { 0: Socket; 1: Socket };
const errorResponse = (err: unknown, id: string) => {
  const error = failure(err, id);
  return json(error.body, error.status);
};
const browserRoutes = new Set([
  "/v1/invites/redeem", "/v1/auth/refresh", "/v1/rooms", "/v1/ws",
  ...["turn", "session", "publish", "ready", "subscribe", "renegotiate", "close", "unsubscribe"]
    .map((route) => "/v1/rtc/" + route),
]);
const webProtocol = "pico.v1";
function cors(response: Response, origin: string) {
  const headers = new Headers(response.headers);
  headers.set("Access-Control-Allow-Origin", origin);
  headers.set("Vary", "Origin");
  headers.set("Cache-Control", "no-store");
  return new Response(response.body, { status: response.status, headers });
}
export default {
  async fetch(request: Request, env: Env) {
    let browserOrigin: string | null = null;
    try {
      const url = new URL(request.url);
      ensure(url.protocol === "https:" && !url.search, 403, "NATIVE_TLS_REQUIRED");
      const origin = request.headers.get("Origin");
      const method = ["/v1/rooms", "/v1/ws"].includes(url.pathname) ? "GET" : "POST";
      if (origin !== null) {
        ensure(
          env.WEB_ORIGIN && /^https:\/\/[a-z0-9.-]+(?::[0-9]+)?$/i.test(env.WEB_ORIGIN) &&
          origin === env.WEB_ORIGIN && browserRoutes.has(url.pathname),
          403,
          "WEB_ORIGIN_FORBIDDEN",
        );
        browserOrigin = origin;
        if (request.method === "OPTIONS") {
          ensure(url.pathname !== "/v1/ws" && request.headers.get("Access-Control-Request-Method") === method);
          const headers = { "Access-Control-Allow-Methods": method,
            "Access-Control-Allow-Headers": "Authorization, Content-Type", "Access-Control-Max-Age": "600" };
          return cors(new Response(null, { status: 204, headers }), origin);
        }
      }
      ensure(url.pathname.startsWith("/v1/") && request.method === method);
      if (browserOrigin && url.pathname === "/v1/ws") {
        const offered = (request.headers.get("Sec-WebSocket-Protocol") ?? "").split(",").map((p) => p.trim());
        const match = offered[1]?.match(/^auth\.([0-9a-f]{64})$/);
        ensure(offered.length === 2 && offered[0] === webProtocol && match &&
          !request.headers.has("Authorization"), 401, "AUTH_REQUIRED");
        const headers = new Headers(request.headers);
        headers.set("Authorization", "Bearer " + match[1]);
        headers.set("Sec-WebSocket-Protocol", webProtocol);
        request = new Request(request, { headers });
      }
      const response = await env.COMMUNITY.getByName("default").fetch(request);
      return browserOrigin && response.status !== 101
        ? cors(response, browserOrigin) : response;
    } catch (err) {
      const response = errorResponse(err, crypto.randomUUID());
      return browserOrigin ? cors(response, browserOrigin) : response;
    }
  },
};
async function body(request: Request): Promise<Data> {
  if (request.method === "GET") return {};
  ensure(
    request.body &&
      Number(request.headers.get("content-length")) <= 65536 &&
      /^application\/json(?:;|$)/i.test(request.headers.get("content-type") ?? ""),
  );
  const reader = request.body.getReader();
  const decoder = new TextDecoder("utf-8", { fatal: true });
  let raw = "",
    size = 0;
  try {
    while (true) {
      const { value, done } = await reader.read();
      if (done) break;
      size += value.length;
      if (size > 65536) {
        void reader.cancel();
        ensure(false);
      }
      raw += decoder.decode(value, { stream: true });
    }
    return parse(raw + decoder.decode());
  } catch {
    ensure(false, 400, "INVALID_BODY");
  }
}
export class Community {
  private readonly ctx: Context;
  private readonly env: Env;
  constructor(ctx: Context, env: Env) {
    this.ctx = ctx;
    this.env = env;
  }
  private async load(now: number) {
    return (await this.ctx.storage.get<State>("community")) ?? empty(now);
  }
  private async save(old: State, next: State, id: string, now: number, retry = false) {
    const previous = snapshot(old), fresh = snapshot(next);
    const changed = JSON.stringify(previous) !== JSON.stringify(fresh);
    const state = changed ? { ...next, revision: old.revision + 1 } : next;
    const store = this.ctx.storage;
    if ((state.peers.length || state.pending.length) && !(await store.getAlarm()))
      await store.setAlarm(now + 30_000);
    await store.put("community", state);
    notify(this.ctx, state, id, previous, changed ? { ...fresh, revision: state.revision } : undefined);
    if (state.pending.length && (retry || state.pending.length > old.pending.length)) {
      const cleaned = await flush(state, this.env);
      await store.put("community", cleaned);
      return cleaned;
    }
    return state;
  }
  private async dispatch(request: Request, s: State, data: Data, now: number): Promise<Result> {
    const path = new URL(request.url).pathname.slice(4);
    if (path === "invites/redeem") return redeem(s, data, now);
    if (path === "auth/refresh") return refresh(s, data, now);
    if (path.startsWith("admin/")) return admin(request, this.env, s, path.slice(6), data, now);
    const device = await authorize(request, s, now);
    if (path === "rooms") return { next: s, body: {} };
    if (path === "ws") {
      ensure(request.headers.get("Upgrade")?.toLowerCase() === "websocket");
      return { next: attach(s, device.device_id, now).next, body: { device_id: device.device_id } };
    }
    ensure(path.startsWith("rtc/"));
    return rtc(this.env, s, device.device_id, path.slice(4), data, now);
  }
  private upgrade(s: State, id: string, device: unknown, browser: boolean) {
    const peer = s.peers.find((p) => p.device_id === device);
    ensure(peer, 503, "NO_BINDING");
    const pair = new WebSocketPair();
    this.ctx.acceptWebSocket(pair[1]);
    pair[1].serializeAttachment({ device_id: peer.device_id, epoch: peer.epoch });
    emit(pair[1], s, "snapshot", id, snapshot(s));
    const init = { status: 101, webSocket: pair[0],
      headers: browser ? { "Sec-WebSocket-Protocol": webProtocol } : undefined };
    return new Response(null, init);
  }
  private async respond(request: Request, data: Data | null, id: string) {
    const now = Date.now(),
      old = await this.load(now);
    const ip = request.headers.get("CF-Connecting-IP") ?? "unknown";
    let s: State = maintain(old, now, this.env);
    let result: Result;
    try {
      ensure(!s.buckets.some((b) => b.key === "error:" + ip && b.count >= 30), 429, "RATE_LIMIT");
      s = rate(s, "http:" + ip, 240, now);
      ensure(data, 400, "INVALID_BODY");
      if (data.request_id !== undefined) id = text(data.request_id);
      result = await this.dispatch(request, s, data, now);
    } catch (err) {
      try {
        s = rate(s, "error:" + ip, 30, now);
      } catch (limit) {
        err = limit;
      }
      await this.save(old, s, id, now);
      return errorResponse(err, id);
    }
    const final = await this.save(old, result.next, id, now);
    const path = new URL(request.url).pathname;
    if (path === "/v1/rtc/close" || path === "/v1/rtc/unsubscribe")
      ensure(!final.pending.some((c) => c.session === data.session), 503, "CLOSE_PENDING");
    if (path === "/v1/ws") return this.upgrade(final, id, result.body.device_id,
      request.headers.has("Origin") && request.headers.get("Sec-WebSocket-Protocol") === webProtocol);
    return json(path === "/v1/rooms" ? snapshot(final) : result.body);
  }
  async fetch(request: Request) {
    // Parse before the gate to keep slow uploads outside the critical section.
    // Even malformed bodies cross the rate limiter. Never reject the gate on an API error.
    const data = await body(request).catch(() => null);
    const id: string = crypto.randomUUID();
    return this.ctx.blockConcurrencyWhile(() =>
      this.respond(request, data, id).catch((err) =>
        errorResponse(
          err,
          typeof data?.request_id === "string" && /^[A-Za-z0-9._:-]{1,96}$/.test(data.request_id)
            ? data.request_id
            : id,
        ),
      ),
    );
  }
  async webSocketMessage(ws: Socket, data: string | ArrayBuffer) {
    await this.ctx.blockConcurrencyWhile(async () => {
      const now = Date.now(),
        old = await this.load(now);
      let s: State = maintain(old, now, this.env),
        id: string = crypto.randomUUID();
      const peer = bound(s, ws);
      if (!peer) {
        ws.close(4001);
        await this.save(old, s, id, now);
        return;
      }
      let msg: Data;
      try {
        s = rate(s, "ws:" + peer.device_id, 120, now);
        ensure(typeof data === "string" && data.length <= 4096);
        msg = parse(data);
        id = text(msg.request_id);
        s = handle(s, peer, msg, this.env, now);
      } catch (err) {
        const final = await this.save(old, s, id, now);
        emit(ws, final, "error", id, failure(err, id).body.error);
        return;
      }
      const final = await this.save(old, s, id, now);
      if (msg.type === "ping") emit(ws, final, "pong", id, {});
      else if (final.revision === old.revision) emit(ws, final, "snapshot", id, snapshot(final));
    });
  }
  async webSocketClose(ws: Socket) {
    await this.ctx.blockConcurrencyWhile(async () => {
      const now = Date.now(),
        old = await this.load(now);
      const s = maintain(old, now, this.env),
        peer = bound(s, ws);
      await this.save(old, peer ? depart(s, peer.device_id) : s, crypto.randomUUID(), now);
    });
  }
  async webSocketError(ws: Socket) {
    return this.webSocketClose(ws);
  }
  async alarm() {
    await this.ctx.blockConcurrencyWhile(async () => {
      const now = Date.now(),
        old = await this.load(now),
        s = maintain(old, now, this.env);
      if (s.peers.length || s.pending.length) await this.ctx.storage.setAlarm(now + 30_000);
      await this.save(old, s, crypto.randomUUID(), now, true);
    });
  }
}
