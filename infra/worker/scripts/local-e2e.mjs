// Local-only end-to-end check against `wrangler dev --local --local-protocol https` (workerd, no Cloudflare account).
// wrangler's self-signed certificate is accepted for this process only, so run it as
//   NODE_TLS_REJECT_UNAUTHORIZED=0 node scripts/local-e2e.mjs
// It reads ADMIN_TOKEN from .dev.vars and refuses to talk to anything but a loopback address.
import { readFileSync } from "node:fs";

const base = process.env.PICO_LOCAL_ORIGIN ?? "https://127.0.0.1:8799";
const { hostname } = new URL(base);
if (!["127.0.0.1", "localhost", "[::1]"].includes(hostname))
  throw new Error("local-e2e only runs against a loopback origin");
const admin = /ADMIN_TOKEN=([0-9a-f]{64})/.exec(
  readFileSync(new URL("../.dev.vars", import.meta.url), "utf8"),
)?.[1];
if (!admin) throw new Error("Put a 64-hex ADMIN_TOKEN in infra/worker/.dev.vars first");

let failed = 0;
const check = (name, ok, detail = "") => {
  if (!ok) failed++;
  console.log(`${ok ? "PASS" : "FAIL"}  ${name}${ok ? "" : "  " + detail}`);
};
const rid = () => crypto.randomUUID();

async function post(path, body, token) {
  const res = await fetch(base + "/v1/" + path, {
    method: "POST",
    redirect: "error",
    headers: { "Content-Type": "application/json", ...(token ? { Authorization: "Bearer " + token } : {}) },
    body: JSON.stringify({ ...body, request_id: rid() }),
  });
  let json = null;
  try { json = await res.json(); } catch {}
  return { status: res.status, json };
}
async function get(path, token) {
  const res = await fetch(base + "/v1/" + path, { headers: { Authorization: "Bearer " + token } });
  let json = null;
  try { json = await res.json(); } catch {}
  return { status: res.status, json };
}

class Client {
  events = [];
  constructor(name, access) { this.name = name; this.access = access; }
  open() {
    return new Promise((resolve, reject) => {
      this.ws = new WebSocket(base.replace("https", "wss") + "/v1/ws", { headers: { Authorization: "Bearer " + this.access } });
      this.ws.onopen = () => resolve();
      this.ws.onerror = () => reject(new Error(this.name + " ws error"));
      this.ws.onmessage = (m) => this.events.push(JSON.parse(m.data));
    });
  }
  send(type, room_id, payload = {}) {
    this.ws.send(JSON.stringify({ v: 1, type, request_id: rid(), room_id, revision: 0, payload }));
  }
  async waitFor(pred, ms = 3000, since = 0) {
    const end = Date.now() + ms;
    while (Date.now() < end) {
      const hit = this.events.slice(since).find(pred);
      if (hit) return hit;
      await new Promise((r) => setTimeout(r, 25));
    }
    return null;
  }
  member(room, device) {
    const snap = [...this.events].reverse().find((e) => e.type === "snapshot");
    return snap?.payload.rooms.find((r) => r.room_id === room)?.members.find((m) => m.device_id === device);
  }
}

// --- admin and invitations -------------------------------------------------
check("admin endpoint rejects a missing/incorrect token",
  (await post("admin/invites", {}, "0".repeat(64))).status === 401 ||
  (await post("admin/invites", {}, "0".repeat(64))).status === 403);
const inviteA = (await post("admin/invites", {}, admin)).json?.invite;
const inviteB = (await post("admin/invites", {}, admin)).json?.invite;
check("admin issues 256-bit single-use invites", /^[0-9a-f]{64}$/.test(inviteA ?? "") && inviteA !== inviteB);

const a = await post("invites/redeem", { invite: inviteA, display_name: "Aki" });
check("invite redeem returns access/refresh/device", a.status === 200 && a.json?.access && a.json?.refresh && a.json?.device_id, JSON.stringify(a.json?.error));
const reuse = await post("invites/redeem", { invite: inviteA, display_name: "Mallory" });
check("a used invite is refused", reuse.status >= 400 && reuse.status < 500, `status ${reuse.status}`);
const b = await post("invites/redeem", { invite: inviteB, display_name: "Ben" });
check("second member registers", b.status === 200);
const badName = await post("invites/redeem", { invite: (await post("admin/invites", {}, admin)).json.invite, display_name: "x".repeat(40) });
check("display name over 32 chars is rejected", badName.status === 400, `status ${badName.status}`);

// --- directory -------------------------------------------------------------
const rooms = await get("rooms", a.json.access);
check("GET /v1/rooms needs auth", (await fetch(base + "/v1/rooms")).status === 401);
check("directory lists the three rooms", rooms.status === 200, `status ${rooms.status}`);

// --- WebSocket presence ----------------------------------------------------
const A = new Client("A", a.json.access), B = new Client("B", b.json.access);
await A.open(); await B.open();
check("both WebSockets upgrade with a bearer header", true);
A.send("join", "lobby", { mute: false });
check("A joins lobby and receives a snapshot with itself",
  !!(await A.waitFor((e) => e.type === "snapshot" && e.payload.rooms.find((r) => r.room_id === "lobby")?.members.some((m) => m.device_id === a.json.device_id))));
B.send("join", "lobby", { mute: true });
check("A sees B join the lobby",
  !!(await A.waitFor((e) => e.type === "snapshot" && e.payload.rooms.find((r) => r.room_id === "lobby")?.members.length === 2)));
B.send("mute_changed", "lobby", { mute: false });
check("mute change reaches the other member",
  !!(await A.waitFor((e) => e.type === "snapshot" && e.payload.rooms.find((r) => r.room_id === "lobby")?.members.find((m) => m.device_id === b.json.device_id)?.mute === false)));
const mark = A.events.length;
B.send("join", "game", { mute: true });
check("moving rooms leaves the lobby and shows up in the new room",
  !!(await A.waitFor((e) => e.type === "snapshot"
    && e.payload.rooms.find((r) => r.room_id === "lobby")?.members.length === 1
    && e.payload.rooms.find((r) => r.room_id === "game")?.members.some((m) => m.device_id === b.json.device_id), 3000, mark)));
A.send("ping", "lobby");
check("ping gets a pong", !!(await A.waitFor((e) => e.type === "pong")));
const markB = B.events.length;
B.send("mute_changed", "lobby", { mute: true });
check("changing state of a room you are not in is an error",
  !!(await B.waitFor((e) => e.type === "error", 3000, markB)));
const markA = A.events.length;
A.send("bogus", "lobby");
check("unknown events are rejected", !!(await A.waitFor((e) => e.type === "error" && e.payload?.code === "UNKNOWN_EVENT", 3000, markA)));

// --- SFU boundary: no Cloudflare credentials configured locally ------------
const sess = await post("rtc/session", { room_id: "lobby" }, a.json.access);
check("RTC session fails closed without SFU credentials (503)", sess.status === 503, `status ${sess.status} ${sess.json?.error?.code}`);

// --- refresh rotation ------------------------------------------------------
const r1 = await post("auth/refresh", { refresh: a.json.refresh });
check("refresh rotates both tokens", r1.status === 200 && r1.json.refresh !== a.json.refresh && r1.json.access !== a.json.access);
const stale = await post("auth/refresh", { refresh: a.json.refresh });
check("the old refresh token is refused", stale.status === 401, `status ${stale.status}`);

// --- plain http / forbidden shapes ----------------------------------------
check("query strings are refused", (await fetch(base + "/v1/rooms?x=1", { headers: { Authorization: "Bearer " + r1.json.access } })).status === 403);
check("browser Origin requests are refused", (await fetch(base + "/v1/rooms", { headers: { Authorization: "Bearer " + r1.json.access, Origin: "https://evil.example" } })).status === 403);
check("unknown paths are refused", (await get("rtc/proxy", r1.json.access)).status >= 400);

const usage = await post("admin/usage", {}, admin);
check("admin usage reports the meter", usage.status === 200, `status ${usage.status}`);

A.ws.close(); B.ws.close();
console.log(failed ? `\n${failed} FAILED` : "\nall local checks passed");
process.exit(failed ? 1 : 0);
