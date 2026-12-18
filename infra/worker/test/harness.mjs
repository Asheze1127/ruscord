import assert from "node:assert/strict";
import api, { Community } from "../dist/index.js";

class Socket {
  events = [];
  attached;
  closed = false;
  send(raw) {
    this.events.push(JSON.parse(raw));
  }
  close() {
    this.closed = true;
  }
  serializeAttachment(value) {
    this.attached = structuredClone(value);
  }
  deserializeAttachment() {
    return structuredClone(this.attached);
  }
}
class Pair {
  0 = new Socket();
  1 = new Socket();
}
const BaseResponse = globalThis.Response;
class WorkerResponse extends BaseResponse {
  constructor(body, init) {
    if (init?.status === 101) {
      super(null, { headers: init.headers });
      Object.defineProperty(this, "status", { value: 101 });
      this.webSocket = init.webSocket;
    } else super(body, init);
  }
}

export const offer = (mid, kind = "audio") =>
  [
    "v=0",
    "o=- 1 2 IN IP4 127.0.0.1",
    "s=-",
    "t=0 0",
    "m=" + kind + " 9 UDP/TLS/RTP/SAVPF 111",
    "a=mid:" + mid,
    "a=sendonly",
    kind === "audio" ? "a=rtpmap:111 opus/48000/2" : "a=rtpmap:111 H264/90000",
    "",
  ].join("\r\n");

export function harness(t, vars = {}) {
  const env = {
    ADMIN_TOKEN: Array.from(crypto.getRandomValues(new Uint8Array(32)), (n) =>
      n.toString(16).padStart(2, "0"),
    ).join(""),
    SFU_APP_ID: crypto.randomUUID(),
    SFU_APP_SECRET: crypto.randomUUID(),
    TURN_KEY_ID: crypto.randomUUID(),
    TURN_KEY_SECRET: crypto.randomUUID(),
    ...vars,
  };
  const calls = [],
    sockets = [],
    logs = [];
  const db = new Map();
  let time = Date.UTC(2026, 1, 12);
  let fail = false,
    resets = 0;
  const runtime = {
    storage: {
      get: async (key) => structuredClone(db.get(key)),
      put: async (key, v) => db.set(key, structuredClone(v)),
      setAlarm: async (ts) => db.set("alarm", ts),
      getAlarm: async () => db.get("alarm") ?? null,
    },
    acceptWebSocket(ws) {
      sockets.push(ws);
    },
    getWebSockets() {
      return sockets.filter((ws) => !ws.closed);
    },
    blockConcurrencyWhile(f) {
      const prev = this.tail ?? Promise.resolve();
      const result = prev.then(f);
      this.tail = result.catch(() => {
        resets++;
      });
      return result;
    },
  };
  let obj = new Community(runtime, env);
  env.COMMUNITY = {
    getByName: (name) => {
      assert.equal(name, "default");
      return obj;
    },
  };
  t.mock.method(Date, "now", () => time);
  t.mock.method(console, "warn", (...args) => logs.push(args));
  t.mock.method(console, "error", (...args) => logs.push(args));
  const saved = globalThis.WebSocketPair;
  globalThis.WebSocketPair = Pair;
  globalThis.Response = WorkerResponse;
  t.after(() => {
    globalThis.Response = BaseResponse;
    globalThis.WebSocketPair = saved;
  });
  t.mock.method(globalThis, "fetch", async (url, opts) => {
    assert.ok(url.startsWith("https://rtc.live.cloudflare.com/v1/"));
    assert.equal(opts.redirect, "error");
    const body = opts.body ? JSON.parse(opts.body) : null;
    calls.push({ url, body, method: opts.method });
    const isTurn = url.endsWith("credentials/generate-ice-servers");
    assert.equal(
      new Headers(opts.headers).get("authorization"),
      "Bearer " + (isTurn ? env.TURN_KEY_SECRET : env.SFU_APP_SECRET),
    );
    if (fail === "partial")
      return Response.json({
        tracks: [
          { mid: "0", errorCode: "close_track_error" },
          { mid: "1", errorCode: "internal_error" },
        ],
      });
    if (fail === "closed")
      return Response.json({ tracks: body.tracks.map((t) => ({ ...t, errorCode: "close_track_error" })) });
    if (fail) return Response.json({ tracks: [{ errorCode: "bad", errorDescription: "sensitive SDP" }] });
    if (isTurn)
      return Response.json({
        iceServers: [
          { urls: ["turn:turn.cloudflare.com:3478?transport=udp"], username: "u", credential: "p" },
        ],
      });
    if (url.endsWith("/sessions/new")) {
      assert.equal(body, null);
      return Response.json({ sessionId: crypto.randomUUID() });
    }
    if (url.endsWith("/tracks/new")) {
      const first = body.tracks[0];
      if (first.location === "local")
        return Response.json({ tracks: [first], sessionDescription: { type: "answer", sdp: "answer" } });
      return Response.json({
        tracks: [{ ...first, mid: String(calls.length) }],
        sessionDescription: { type: "offer", sdp: "offer" },
        requiresImmediateRenegotiation: true,
      });
    }
    if (url.endsWith("/tracks/close")) {
      assert.equal(body.force, true);
      return Response.json({ tracks: body.tracks });
    }
    assert.ok(url.endsWith("/renegotiate"));
    assert.equal(body.sessionDescription.type, "answer");
    return Response.json({});
  });
  async function request(path, body, token, expected = 200, extra = {}) {
    const headers = { "content-type": "application/json", "CF-Connecting-IP": "127.0.0.1", ...extra };
    if (token) headers.Authorization = "Bearer " + token;
    const r = await api.fetch(
      new Request("https://testing.invalid/v1/" + path, {
        method: body ? "POST" : "GET",
        headers,
        body: body ? JSON.stringify({ request_id: crypto.randomUUID(), ...body }) : undefined,
      }),
      env,
    );
    if (r.webSocket) return sockets.at(-1);
    const json = await r.json();
    assert.equal(r.status, expected, "request " + path + " returned " + (json.error?.code ?? r.status));
    if (expected !== 200) {
      assert.ok(json.error?.code);
      assert.ok(json.error?.message);
      assert.ok(json.error?.request_id);
    }
    return json;
  }
  const admin = (action, body = {}, status) => request("admin/" + action, body, env.ADMIN_TOKEN, status);
  const invite = async () => (await admin("invites")).invite;
  const register = async (display_name = "Alice") =>
    request("invites/redeem", { invite: await invite(), display_name });
  const connect = (user, status) => request("ws", null, user.access, status, { upgrade: "websocket" });
  async function event(ws, type, room_id = "lobby", payload = {}, request_id = crypto.randomUUID()) {
    await obj.webSocketMessage(
      ws,
      JSON.stringify({ v: 1, type, room_id, revision: 0, payload, request_id }),
    );
    return ws.events.at(-1);
  }
  const join = async (name, room = "lobby") => {
    const user = await register(name);
    const ws = await connect(user);
    assert.equal(ws.events.at(-1).type, "snapshot");
    assert.equal((await event(ws, "join", room, { mute: false, deafen: false })).type, "snapshot");
    return { ...user, ws };
  };
  const rtc = (user, path, body, expected) => request("rtc/" + path, body, user.access, expected);
  const session = async (user, room_id = "lobby") => (await rtc(user, "session", { room_id })).session;
  const publish = async (user, session, kind = "mic", mid = "0", status = 200) =>
    (
      await rtc(
        user,
        "publish",
        { session, kind, mid, sdp: offer(mid, kind === "screen" ? "video" : "audio") },
        status,
      )
    ).track_id;
  return {
    admin,
    invite,
    register,
    connect,
    event,
    join,
    rtc,
    session,
    publish,
    request,
    edge: (request) => api.fetch(request, env),
    calls,
    logs,
    db,
    resets: () => resets,
    fault: (v) => {
      fail = v;
    },
    wake: () => {
      obj = new Community(runtime, env);
    },
    advance: (ms) => {
      time += ms;
    },
    alarm: () => obj.alarm(),
    close: (ws) => obj.webSocketClose(ws),
    raw: (ws, data) => obj.webSocketMessage(ws, data),
  };
}
